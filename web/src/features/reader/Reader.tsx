// The reader pane: one message, or a whole conversation with its latest open.
import { useEffect, useEffectEvent, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { aiOffered } from "../../lib/ai";
import { EMPTY } from "../../lib/emptyWords";
import { ApiError, post, refusalOf } from "../../lib/api/client";
import type { RsvpDecision } from "../../lib/api/types";
import { BriefPane, findSuggestions, inviteWhen, nextOf, repeats, SuggestionCard, upcomingQuery } from "../assistant";
import { composing, guardLine, isMine, myAddresses, redirectOf, answer, forget, useDraftAhead, useDraftChip, canQuickReply, QUICK } from "../compose";
import { createStore } from "../../lib/store";
import { copyId, copyOf, copyQuery, type Copy } from "../../lib/copy";
import { READ_ONLY_REFUSED, refusedReadOnly } from "../../lib/readOnly";
import { alwaysShows, imageSendersSaid, senderKey, setImageSender } from "../../lib/imageSenders";
import { fileSize } from "../../lib/text";
import { toast } from "../../lib/toast";
import { Icon } from "../../lib/ui/Icon";
import { armDwell, cancelDwell, leavesOrganisation, MailFrame, markOpenedRead, useBody, useReadOnly, useThread, warmMembers, whoOf, type MailBody, type Mailbox, type Opened } from "../mailbox";
import { AiCard, summarize } from "./AiCard";
import { membersOf, readOn, type Member, type ThreadMessage } from "./members";
import { MoreMenu } from "./MoreMenu";
import { ReadMenu } from "./ReadMenu";
import { snoozeAsk } from "../attention";
import { SenderButton } from "../discovery";

type Body = Extract<Opened, { ok: true }>;

export const readFocus = createStore(false);
const narrow = () => matchMedia("(max-width:820px)").matches;

export function setReadFocus(on: boolean) {
  const next = on && !narrow();     // a phone already shows one pane at a time
  readFocus.set(next);
  document.body.classList.toggle("read-focus", next);
}

function Cab({ ca, thread, icon, label, title, onClick, danger, on, children }: { ca: string; thread: boolean; icon: string; label: string; title?: string; onClick: (e: React.MouseEvent<HTMLButtonElement>) => void; danger?: boolean; on?: boolean; children?: ReactNode }) {
  const verb = thread ? { "data-tca": ca } : { "data-ca": ca };
  return (
    <button {...verb} className={`cab${danger ? " cab-del" : ""}${on ? " on" : ""}`} title={title ?? label} aria-label={label} onClick={onClick}>
      <span><Icon name={icon} className={on ? "fill" : undefined} /></span> {children ?? label}
    </button>
  );
}

function ReaderNav({ m }: { m: Mailbox }) {
  const focusing = readFocus.useValue();
  const at = m.place;
  return (
    <span className="rd-nav">
      <button className="cab rd-focus" aria-pressed={focusing} title="Focus reading — hide folders and list (↵)" aria-label="Focus reading" onClick={() => setReadFocus(!focusing)}><span><Icon name="expand" /></span></button>
      {at && <span className="rd-pos">{at.at + 1} of {at.of}</span>}
      <button className="cab" title="Previous (k)" aria-label="Previous message" disabled={!at || at.at <= 0} onClick={() => m.move(-1)}><span><Icon name="up" /></span></button>
      <button className="cab" title="Next (j)" aria-label="Next message" disabled={!at || at.at >= at.of - 1} onClick={() => m.move(1)}><span><Icon name="down" /></span></button>
    </span>
  );
}

// Reply says which of three it is: a draft written ahead, one being written, or just Reply. `to` is the copy it answers.
function Answering({ to, thread, drafts, ai }: { to: Copy | null; thread: boolean; drafts: boolean; ai: boolean }) {
  const written = useDraftChip(to?.key ?? null);
  const chip = ai ? written : undefined;     // AI turned off: a reply written ahead before then isn't offered
  if (to === null) return null;
  const verb = (ca: string) => (thread ? { "data-tca": ca } : { "data-ca": ca });
  return (
    <>
      {chip === "ready"
        ? <button {...verb("draftready")} className="cab cab-draft" title="AI pre-drafted a reply — opens in the composer for review; nothing sends until you do (r)" onClick={() => void answer(to, ai)}><span><Icon name="wind" /></span> Draft ready</button>
        : drafts && chip === "drafting"
          ? <button {...verb("reply")} className="cab cab-drafting" title="AI is drafting a reply in the background — click for a plain reply now" onClick={() => { forget(to.key); void composing.reply(to); }}><span><Icon name="wind" /></span> Drafting…</button>
          : <button {...verb("reply")} className="cab" title="Reply (r)" onClick={() => void composing.reply(to)}><span><Icon name="reply" /></span> Reply</button>}
      <Cab ca="replyall" thread={thread} icon="replyall" label="Reply all" title="Reply all (a)" onClick={() => void composing.reply(to, true)}>All</Cab>
      <Cab ca="forward" thread={thread} icon="forward" label="Forward" title="Forward (f)" onClick={() => void composing.forward(to)} />
    </>
  );
}

function QuickReplies({ to }: { to: Copy }) {
  return (
    <div className="qr-row" role="group" aria-label="Quick replies">
      <span className="qr-k"><Icon name="reply" />Quick reply</span>
      {QUICK.map((q) => <button key={q.key} className="qr" data-qr={q.key} onClick={() => void composing.quickReply(to, q.key)}>{q.chip}</button>)}
    </div>
  );
}

const SAID: Record<RsvpDecision, string> = { accept: "Accepted ✓", tentative: "Tentative ?", decline: "Declined ✕" };

function Rsvp({ invite }: { invite: Copy }) {
  const [said, setSaid] = useState<{ done: boolean; text: string } | null>(null);
  const reply = async (decision: RsvpDecision) => {
    setSaid({ done: false, text: "Sending RSVP…" });
    try {
      const r = await post("/api/invite/rsvp", { ...copyOf(invite), decision });
      setSaid({ done: true, text: `${SAID[decision]} — reply sent to ${r.organizer || "organizer"}` });
      toast(`RSVP: ${SAID[decision]}`);
      if (r.outbox_id) composing.queued(r.outbox_id, "RSVP", r.undo_seconds);
    } catch (e) {
      if (refusedReadOnly(e)) {   // nothing went: the answers stay, to give once read only is off
        setSaid(null);
        return toast(READ_ONLY_REFUSED);
      }
      setSaid({ done: false, text: e instanceof ApiError ? `Couldn’t RSVP: ${e.message}` : "Couldn’t RSVP" });
      toast("RSVP failed");
    }
  };
  return (
    <div className="inv-rsvp" data-rsvp-key={invite.key}>
      {said
        ? <span className={said.done ? "inv-done" : "inv-sending"}>{said.text}</span>
        : (
          <>
            <button className="inv-yes" data-rsvp="accept" onClick={() => void reply("accept")}>✓ Accept</button>
            <button className="inv-maybe" data-rsvp="tentative" onClick={() => void reply("tentative")}>? Maybe</button>
            <button className="inv-no" data-rsvp="decline" onClick={() => void reply("decline")}>✕ Decline</button>
          </>
        )}
    </div>
  );
}

// The verbs both views share, ahead of filing.
function Triage({ m, thread, ai }: { m: Mailbox; thread: boolean; ai: boolean }) {
  const target = m.target();
  const later = m.folder === "__replylater__", muted = m.folder === "__muted__", waiting = m.folder === "__waiting__";
  return (
    <>
      {ai && (
        <>
          <Cab ca="summarize" thread={thread} icon="wind" label="Summarize" title="AI summary (i)" onClick={() => { if (target) void summarize(target); }} />
          <Cab ca="extract" thread={thread} icon="todo" label="Find events and tasks" title="Find events and tasks in this message" onClick={() => { const to = m.replyTo(); if (to) void findSuggestions(to); }}>Find dates</Cab>
        </>
      )}
      <Cab ca="snooze" thread={thread} icon="clock" label="Snooze" title="Snooze (h)" onClick={(e) => { if (target && m.openId !== null) snoozeAsk.set({ target, rows: [m.openId], anchor: e.currentTarget, canUnsnooze: m.folder === "__snoozed__" }); }} />
      {later
        ? <Cab ca="rldone" thread={thread} icon="check" label="Done" title="Done — remove from Reply later" onClick={m.replyLaterDone} />
        : <Cab ca="replylater" thread={thread} icon="bookmark" label="Reply later" title="Reply later (l)" onClick={m.replyLater}>Later</Cab>}
      {muted
        ? <Cab ca="unmute" thread={thread} icon="bell-off" label="Unmute" title="Unmute thread (w)" onClick={m.unmute} />
        : <Cab ca="mute" thread={thread} icon="bell-off" label="Mute" title="Mute thread (w)" onClick={m.mute} />}
      {waiting && <Cab ca="dismiss" thread={thread} icon="check" label="Done" title="Dismiss follow-up" onClick={m.dismissFollowup} />}
    </>
  );
}

function UpNext({ m, canArchive }: { m: Mailbox; canArchive: boolean }) {
  const i = m.rows.findIndex((r) => r.id === m.openId);
  if (i < 0) return null;
  const next = m.rows[i + 1];
  if (!next && m.place && m.place.at < m.place.of - 1) return null;     // the list goes on past the rows the page holds
  if (!next) return <div className="rd-next end">That’s the last one in this list.</div>;
  return (
    <div className="rd-next">
      <div className="rdn-t">
        <span className="rdn-k">Up next</span>
        <span className="rdn-who">{whoOf(next, myAddresses(m.digest)).name}</span>
        <span className="rdn-sj">{next.subject || "(no subject)"}</span>
      </div>
      {canArchive && <button className="cab" title="Archive this one and open the next (e)" onClick={() => m.fileOpen("archive")}><span><Icon name="archive" /></span> Archive &amp; next</button>}
      <button className="cab" title="Next (j)" onClick={() => m.move(1)}><span>↓</span> Next</button>
    </div>
  );
}

function ExternalBar({ d, blocked }: { d: Body; blocked: number }) {
  const domain = (d.from_addr ?? "").split("@")[1]?.toLowerCase();
  return (
    <div className="rd-extbar">
      <span className="ext">External{domain ? ` · ${domain}` : ""}</span>
      <span className="shield"><Icon name="shield" /> Sandboxed{blocked ? ` · ${blocked} tracker${blocked > 1 ? "s" : ""} blocked` : " · no active content"}</span>
    </div>
  );
}

// A Reply-To that would take an answer out of the sender's organisation. It is drawn here, above the frame, so nothing in the mail
// can draw over it or hide it. The composer asks a wider question, where a reply goes, of any address but the sender's, and shares
// only its reading of the headers (`redirectOf`) and its words: here it has to be worth saying before anyone has decided to reply.
function ReplyGoesElsewhere({ d, mine }: { d: Body; mine: ReadonlySet<string> }) {
  const r = redirectOf(d.reply_to, d.from_addr);
  if (!r || d.is_draft || isMine(r.to, mine) || isMine(r.sender, mine) || !leavesOrganisation(r.to, r.sender)) return null;
  return <div className="rd-replyto" role="note"><Icon name="alert" /> {guardLine({ key: "redirect", ...r }).text}</div>;
}

// When the event is, on the clock Today & next reads: a series says its next time, as Today & next lists it for this
// message, rather than its first.
function InviteWhen({ invite, copy }: { invite: NonNullable<Body["invite"]>; copy: Copy }) {
  const upcoming = useQuery({ ...upcomingQuery, enabled: repeats(invite) }).data?.items ?? [];
  return inviteWhen(invite, nextOf(invite, copy, upcoming));
}

function Invite({ d }: { d: Body }) {
  const v = d.invite;
  if (!v) return null;
  const kinds: Record<string, string> = { REQUEST: "Invitation", REPLY: "RSVP", CANCEL: "Cancelled", COUNTER: "Counter-proposal" };
  const attendees = v.attendees ?? [];
  const names = attendees.slice(0, 8).map((a) => a.name || a.email).join(", ");
  return (
    <div className="invite-card">
      <div className="inv-hd"><Icon name="cal" /> {kinds[v.method] ?? "Event"}{v.status && v.status !== "CONFIRMED" ? ` · ${v.status.toLowerCase()}` : ""}</div>
      <div className="inv-title">{v.summary}</div>
      <div className="inv-line"><Icon name="clock" /> <InviteWhen invite={v} copy={copyOf(d)} />{v.recurrence ? ` · ${v.recurrence}` : ""}</div>
      {v.location && <div className="inv-line"><Icon name="pin" /> {v.location}</div>}
      {v.organizer?.email && <div className="inv-line inv-sub">organizer: {v.organizer.name || v.organizer.email}</div>}
      {names && <div className="inv-line inv-sub">{attendees.length} attendee{attendees.length === 1 ? "" : "s"}: {names}{attendees.length > 8 ? ` +${attendees.length - 8}` : ""}</div>}
      {(v.method === "REQUEST" || !v.method) && v.organizer?.email && <Rsvp invite={copyOf(d)} />}
      {d.invite_part != null && <div className="inv-actions"><a className="inv-dl" href={partUrl(d, d.invite_part)} download="invite.ics">＋ Add to calendar</a></div>}
    </div>
  );
}

// A file of a message, from the copy the reader opened.
const partUrl = (copy: Copy, part: string) => `/api/message/attachment?${copyQuery(copy)}&part_id=${encodeURIComponent(part)}`;

function Attachments({ d }: { d: Body }) {
  const files = (d.attachments ?? []).filter((a) => !(a.is_inline && a.content_id));
  if (!files.length) return null;
  return (
    <div className="rd-attach">
      {files.map((a) => (
        <a key={a.part_id} className="rd-att" href={partUrl(d, a.part_id)} download={a.filename} title={`Download ${a.filename}`}>
          <Icon name="clip" /> <span className="fn">{a.filename}</span> <span className="sz">{fileSize(a.size)}</span> <span className="dl"><Icon name="download" /></span>
        </a>
      ))}
    </div>
  );
}

// What stands around a body in either view, then the body. Asking for images loads its frame again with them, and nothing else.
// A body can take a while: the first open of an older message goes to the server.
function useSlow() {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setSlow(true), 4000);
    return () => clearTimeout(t);
  }, []);
  return slow;
}

function SlowWords({ first, then }: { first: string; then: string }) {
  const slow = useSlow();
  return <div className="nores" role="status"><span className="spin">↻</span> {slow ? then : first}</div>;
}

function Fetching({ whole }: { whole: boolean }) {
  const slow = useSlow();
  return (
    <>
      <div className="rd-skel" role="status" aria-label="Loading"><div className="skb" /><div className="skb" /><div className="skb short" /><div className="skb" /><div className="skb" /><div className="skb short" /></div>
      <div className="rd-skelhint" id="rdSkelHint">{slow && <><span className="spin">↻</span> {whole ? "Still fetching from the server — the first open of an older message can take up to a minute." : "Still fetching this message…"}</>}</div>
    </>
  );
}

// A message's remote images: held back with a click to load them, for this message or always for its sender, or shown, with
// the choice to always show its sender's or, once they always do, to stop. `sender` is null where there is none to say it of:
// your own mail, a draft.
function ImagesBar({ remote, shown, always, sender, load }: { remote: number; shown: boolean; always: boolean; sender: string | null; load: () => void }) {
  const qc = useQueryClient();
  if (remote <= 0) return null;
  const say = (allow: boolean) => {
    if (sender === null) return;
    setImageSender(qc, sender, allow).catch((e: unknown) => toast(e instanceof ApiError && e.detail ? `Couldn’t keep that: ${e.detail}` : "Couldn’t keep that"));
  };
  const alwaysFor = sender !== null && (
    <button className="rd-imgquiet" title={`Show images in every message from ${sender}, now and from now on`} onClick={() => say(true)}>Always for this sender</button>
  );
  if (always) {
    return (
      <div className="rd-imgbar" data-images="always">
        <Icon name="shield" /> This sender’s images always show{" "}
        {sender !== null && <button className="rd-imgquiet" title="Hold this sender’s images back again until you ask for them" onClick={() => say(false)}>Stop</button>}
      </div>
    );
  }
  if (shown) return sender !== null ? <div className="rd-imgbar" data-images="shown"><Icon name="shield" /> Images shown for this message{" "}{alwaysFor}</div> : null;
  return (
    <div className="rd-imgbar" data-images="held">
      <Icon name="shield" /> {remote} remote image{remote > 1 ? "s" : ""} hidden — loading one can let the sender know you opened this email{" "}
      <button onClick={load}>Load images</button>{alwaysFor}
    </div>
  );
}

// `gone`: the server has the message no more, and what was read of it is shown, without what would ask for the rest of it.
function MailContent({ copy, gone: left = false, mine, minHeight, pad, whole = false }: { copy: Copy; gone?: boolean; mine: ReadonlySet<string>; minHeight: number; pad: number; whole?: boolean }) {
  const [images, setImages] = useState(false);
  const said = imageSendersSaid.useValue();
  const { data: d, error, isError, refetch } = useBody(copy);
  const gone = refusalOf(error);     // no such message: it says so, and a retry wouldn't find it either
  if (gone) return <div className="nores">{gone.detail || "error"}</div>;
  if (isError) return <div className="nores">Couldn’t load. <button className="btn-retry" id="rdRetry" onClick={() => void refetch()}>Retry</button></div>;
  if (!d) return <Fetching whole={whole} />;
  // Your own mail and a draft have no sender to say it of.
  const sender = d.is_draft || isMine((d.from_addr ?? "").toLowerCase(), mine) ? null : senderKey(d.from_addr);
  const always = sender !== null && alwaysShows(said, d.from_addr, d.images_allowed);
  const shown = images || always;
  const remote = (d.blocked_images ?? 0) + (d.blocked_css_urls ?? 0);
  return (
    <>
      <ExternalBar d={d} blocked={shown ? 0 : remote} />
      <ReplyGoesElsewhere d={d} mine={mine} />
      {left
        ? <div className="rd-imgbar" role="note"><Icon name="alert" /> Moved or deleted on another device: its pictures and files can’t be opened here</div>
        : (
          <>
            <Invite d={d} />
            <ImagesBar remote={remote} shown={shown} always={always} sender={sender} load={() => setImages(true)} />
            <Attachments d={d} />
          </>
        )}
      <MailFrame body={d as MailBody} images={shown} minHeight={minHeight} pad={pad} />
    </>
  );
}

function MessageView({ copy, m }: { copy: Copy; m: Mailbox }) {
  const { data: d, error } = useBody(copy);
  const row = m.openRow;
  const { key, folder, uid } = copy;
  // Opened unread, it is marked read after a moment on it: decided once, as it opens or as its row first shows, and not before
  // the digest has said whether read only is on (after a reload it can come later). Marked unread again while it's open, it
  // stays so, rather than have the dwell begin again and take that back.
  const told = useReadOnly() !== null;
  const known = row?.seen !== undefined && told;
  const unread = useEffectEvent(() => row?.seen === false);
  useEffect(() => {
    if (known && unread()) armDwell(m.qc, { key, folder, uid });
    return cancelDwell;
  }, [m.qc, key, folder, uid, known]);
  const flagged = row?.flagged ?? false;
  const isDraft = Boolean(d?.is_draft);
  const ai = aiOffered(m.digest?.ai);     // AI turned off: no summary, no dates found, no reply written ahead
  useDraftAhead(d ? copy : null, row?.replyWorthy ?? false, !ai || isDraft || m.folder === "__muted__");
  const mine = myAddresses(m.digest);
  const quick = d && !isDraft && canQuickReply(d.from_addr, mine, row);
  return (
    <>
      <div className="rd-actions">
        <button className="cab rd-back" title="Back to list" onClick={m.close}><span><Icon name="left" /></span> List</button>
        {isDraft
          ? <Cab ca="edit" thread={false} icon="pen" label="Edit" title="Edit draft" onClick={() => void composing.editDraft(copy)} />
          : <><Answering to={copy} thread={false} drafts ai={ai} /><Triage m={m} thread={false} ai={ai} /></>}
        <span className="rd-sp" aria-hidden="true" />
        {!isDraft && <Cab ca="archive" thread={false} icon="archive" label="Archive" title="Archive (e)" onClick={() => m.fileOpen("archive")} />}
        {!isDraft && <Cab ca="move" thread={false} icon="folder" label="Move" title="Move to folder (m)" onClick={m.askMove} />}
        <Cab ca="trash" thread={false} icon="trash" label="Delete" title="Delete (d / ⌫ / #)" danger onClick={() => m.fileOpen("trash")} />
        {!isDraft && (
          <>
            <Cab ca="junk" thread={false} icon="ban" label="Junk" title="Mark junk (b)" onClick={() => m.fileOpen("junk")} />
            <Cab ca="star" thread={false} icon="star" label={flagged ? "Starred" : "Star"} title="Star (s)" on={flagged} onClick={m.star} />
            <Cab ca="unread" thread={false} icon="mail" label="Unread" title="Mark unread (u)" onClick={m.unread} />
            <ReadMenu />
            <MoreMenu />
          </>
        )}
        <ReaderNav m={m} />
      </div>
      {!d && row && !refusalOf(error) && (
        <>
          <div className="rd-top"><span className="rd-tag">{m.title}</span></div>
          <div className="rd-subj">{row.subject}</div>
          <div className="rd-from"><span className="nm">{row.fromName}</span> <span className="ad">{row.fromAddr}</span></div>
        </>
      )}
      {d && (
        <>
          <div className="rd-top"><span className="rd-tag">{m.title}</span><span className="rd-when">{d.date}</span></div>
          <div className="rd-subj">{d.subject || "(no subject)"}</div>
          <div className="rd-from">
            <SenderButton name={d.from_name ?? ""} addr={d.from_addr ?? ""} m={m} facts={isDraft || isMine((d.from_addr ?? "").toLowerCase(), mine) ? null : d.sender} />
            {d.to ? ` · to ${d.to.slice(0, 80)}` : ""}
          </div>
        </>
      )}
      {ai && (
        <>
          <AiCard target={m.target()} row={row} />
          <SuggestionCard copies={[copy]} />
        </>
      )}
      <MailContent key={copyId(copy)} copy={copy} mine={mine} minHeight={400} pad={30} whole />
      {quick && <QuickReplies to={copy} />}
      <UpNext m={m} canArchive={!isDraft} />
    </>
  );
}

// A message of a conversation. `openedOn` is the one the conversation opened on, whose measure it takes.
// `fresh`: the server has said how the conversation stands since it was opened, rather than the page as it last read it.
function Turn({ m, gone, mine, startsOpen, openedOn, fresh, onOpen }: { m: ThreadMessage; gone: boolean; mine: ReadonlySet<string>; startsOpen: boolean; openedOn: boolean; fresh: boolean; onOpen: () => void }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(startsOpen);
  const [wasOpened, setWasOpened] = useState(startsOpen);
  const { key, folder, uid } = m;
  // Opened, it is marked read, once the digest has said read only is off: after a reload that can come after the member.
  // Decided once, as it opens, on the server's word of it: marked unread again while it is open, it stays so.
  const marks = useReadOnly() === false;
  const markRead = useEffectEvent(() => {
    if (!m.seen && !gone) markOpenedRead(qc, { key, folder, uid });
  });
  useEffect(() => {
    if (open && marks && fresh) markRead();
  }, [open, marks, fresh]);
  return (
    <div className={open ? "tmsg open" : "tmsg"} data-key={m.key} data-folder={m.folder} data-uid={m.uid} data-opened-on={openedOn || undefined}>
      <button
        className="tmsg-hd"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
          setWasOpened(true);
          if (!open) onOpen();
        }}
      >
        <span className="tnm">{m.from_name}</span>
        {!m.seen && !wasOpened && <span className="tnew">Unread</span>}
        {m.flagged && <span className="rflag" style={{ color: "var(--gold)" }}><Icon name="star" className="fill" /></span>}
        {m.has_attach && <span className="rflag" style={{ color: "var(--mute)" }}><Icon name="clip" /></span>}
        {m.answered && <span className="tans">↩</span>}
        <span className="tfolder">{m.folder}</span><span className="twhen">{m.when}</span>
        <span className="tsnip">{m.snippet}</span>
      </button>
      {/* Kept once opened, so closing and opening again doesn't reload the frame. */}
      <div className="tmsg-body">{wasOpened && <MailContent copy={copyOf(m)} gone={gone} mine={mine} minHeight={300} pad={24} />}</div>
    </div>
  );
}

// A conversation, which is read again as mail changes (app/realtime.ts). It opens on its latest message. What arrives while
// it is read goes under the rest, closed and unread until it is opened; one already read, as your own reply is once it goes,
// comes open. What a person reads stays where it is: a message filed elsewhere is the same one, and one opened stays though
// the server has it no more.
function ConversationView({ opened, m }: { opened: { id: string; account: string; key: number }; m: Mailbox }) {
  const { data, isError, isFetching, isFetchedAfterMount } = useThread(opened.account, opened.id, opened.key);
  const [settled, setSettled] = useState<string>();
  const [openedByHand, setOpenedByHand] = useState<ReadonlySet<string>>(new Set());
  const [read, setRead] = useState<{ from: typeof data; d: typeof data; members: Member[] }>({ from: undefined, d: undefined, members: [] });
  let shown = read;
  if (data && data !== read.from) {
    // A draft isn't kept once it is gone: it was sent, or thrown away.
    const stays = ({ name, m: x }: Member) => !x.draft && (name === settled || openedByHand.has(name));
    shown = { from: data, d: data.items.length > 0 || !read.d ? data : read.d, members: readOn(read.members, membersOf(data.items), stays) };
    setRead(shown);
  }
  const { d, members } = shown;
  // The message it opens on is its latest as the server says now: one read before and opened again shows what it held then
  // first.
  const last = members.at(-1)?.name;
  if (settled === undefined && last !== undefined && (isFetchedAfterMount || !isFetching)) setSettled(last);
  const openedOn = settled ?? last;
  const startsOpen = ({ name, m: x }: Member) => name === openedOn || (name === last && x.seen);
  const latest = members.find(({ m: x }) => x.key === d?.reply_key)?.m;
  const replyTo = latest ? copyOf(latest) : null;
  const ai = aiOffered(m.digest?.ai);
  useDraftAhead(replyTo, false, !ai || m.folder === "__muted__");
  const mine = myAddresses(m.digest);
  const quick = latest && canQuickReply(latest.from_addr, mine, { isJunk: Boolean(latest.is_junk), bucket: m.openRow?.bucket });
  const qc = useQueryClient();
  const joined = data && data.items.length > 0 && data.thread_id !== opened.id ? data.thread_id : undefined;
  const goOn = useEffectEvent((id: string) => {
    qc.setQueryData(["thread", opened.account, id], data);
    m.goOnUnder(id);
  });
  useEffect(() => {
    if (joined) goOn(joined);
  }, [joined]);
  // The members still closed, made ready: one that opens by itself, or was read already, needs nothing.
  const closed = members.filter((x) => !x.gone && !startsOpen(x) && qc.getQueryData(["body", x.m.key, x.m.folder, x.m.uid]) === undefined).map((x) => x.m);
  const closedNow = closed.map(copyId).join("\n");   // by value: the array itself is new each render
  const warmClosed = useEffectEvent((wanted: () => boolean) => void warmMembers(closed, wanted));
  useEffect(() => {
    let wanted = true;
    warmClosed(() => wanted);
    return () => { wanted = false; };
  }, [closedNow]);
  return (
    <>
      <div className="rd-actions">
        <button className="cab rd-back" title="Back to list" onClick={m.close}><span><Icon name="left" /></span> List</button>
        <Answering to={replyTo} thread drafts={false} ai={ai} />
        <Triage m={m} thread ai={ai} />
        <span className="rd-sp" aria-hidden="true" />
        <Cab ca="archive" thread icon="archive" label="Archive conversation" title="Archive conversation (e)" onClick={() => m.fileOpen("archive")}>Archive</Cab>
        <Cab ca="move" thread icon="folder" label="Move conversation" title="Move conversation to folder (m)" onClick={m.askMove}>Move</Cab>
        <Cab ca="trash" thread icon="trash" label="Delete conversation" title="Delete conversation (d / ⌫ / #)" danger onClick={() => m.fileOpen("trash")}>Delete</Cab>
        <ReadMenu />
        <MoreMenu />
        <ReaderNav m={m} />
      </div>
      {isError && !d && <div className="nores">Couldn’t load.</div>}
      {d && members.length > 0 && (
        <>
          <div className="rd-subj">{members[0]!.m.subject || "(no subject)"} <span className="thr-n">{members.length} message{members.length === 1 ? "" : "s"}</span></div>
          {ai && (
            <>
              <AiCard target={m.target()} row={m.openRow} />
              <SuggestionCard copies={members.map((x) => copyOf(x.m))} />
            </>
          )}
          <div className="thread" id="thread">
            {members.map((x) => <Turn key={x.name} m={x.m} gone={Boolean(x.gone)} mine={mine} startsOpen={startsOpen(x)} openedOn={x.name === openedOn} fresh={settled !== undefined} onOpen={() => setOpenedByHand((was) => new Set(was).add(x.name))} />)}
          </div>
          {quick && replyTo && <QuickReplies to={replyTo} />}
          <UpNext m={m} canArchive />
        </>
      )}
      {!d && !isError && <SlowWords first="Loading conversation…" then="Still fetching — the first open can be slow." />}
    </>
  );
}

export function Reader({ m }: { m: Mailbox }) {
  const { opened } = m;
  if (!opened && m.inInbox && !m.searching) return <section className="reader brief-pane" id="reader" data-mm="reader"><BriefPane m={m} /></section>;
  if (!opened) {
    const reading = m.list.syncing;
    return <section className="reader empty-pane" id="reader" data-mm="reader">{m.all.length ? EMPTY.noneOpen : m.list.isPending ? "" : reading ? "Reading this folder for the first time…" : EMPTY.folder}</section>;
  }
  return (
    <section className="reader" id="reader" aria-label="Message" data-mm="reader">
      {opened.kind === "message"
        ? <MessageView key={copyId(opened)} copy={copyOf(opened)} m={m} />
        : <ConversationView key={m.openedAs} opened={opened} m={m} />}
    </section>
  );
}
