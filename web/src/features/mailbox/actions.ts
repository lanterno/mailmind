// What you can do to mail from anywhere: the list, the reader, the keyboard. Filing hides the row at once and asks the
// server (`showAhead`); an answer of no, no answer, or a no after the answer (`givenBack`), is said, and the row is there
// again. Each verb is one of the core's commands (`Command`, posted to /api/command), whatever it is about: one row, a
// conversation, or every row marked, each by its name (`RowName`).
import type { QueryClient } from "@tanstack/react-query";
import { post, refusalOf, saidOf } from "../../lib/api/client";
import type { GetAnswers } from "../../lib/api/types";
import { currentRoute, go, type Route } from "../../app/route";
import { createStore } from "../../lib/store";
import { alone, copyId, type Copy } from "../../lib/copy";
import type { Command, CommandDone, FilingVerb, MailFlag, RowName, SnoozeWhen } from "../../lib/contract";
import { readOnlyOr, undoWaits } from "../../lib/readOnly";
import { toast, toastUnderWay } from "../../lib/toast";
import { showAhead } from "./ahead";
import { again, listsChanged } from "./data";
import { isAnswering, lastRefused, offerAgain, takeOffer, verbAsked, withdrawOffer } from "./offers";
import { filedWords, sameRow, type Row } from "./rows";

export type Filing = FilingVerb;

const WORDS: Record<Filing, { verb: string; act: string }> = {
  archive: { verb: "Archived", act: "archive" },
  trash: { verb: "Trashed", act: "delete" },
  junk: { verb: "Marked junk", act: "mark junk" },
};

// A card on the brief or in Commitments has no list behind it to see the row leave, so it says where the mail went.
const FROM_A_CARD: Partial<Record<Filing, { said: string; undo: string }>> = {
  archive: { said: "Archived · in the mailbox's Archive", undo: "Archived" },
  trash: { said: "Deleted · in the mailbox's Trash", undo: "Deleted" },
};

// The rows x has marked, each as it was when marked (`sameRow` says which it is now): a held list keeps only the rows near what
// it shows, and a row marked and scrolled far past is still among what the verbs act on. With any marked, the verb keys act on
// the whole set.
export const marked = createStore<readonly Row[]>([]);
export function toggleMark(row: Row) {
  const others = marked.get().filter((was) => !sameRow(was, row));
  marked.set(others.length < marked.get().length ? others : [...others, row]);
}
export const clearMarks = () => marked.set([]);
// What left the list is no longer marked: a verb on what is marked must not reach one that has gone. A conversation goes by its
// name, whichever of its messages it was marked by.
export function unmark(left: RowName[]) {
  const stay = marked.get().filter((was) => !left.some(({ copy, conversation }) => copyId(copy) === was.id
    || (conversation && conversation.account === was.account && conversation.thread_id === was.threadId)));
  if (stay.length < marked.get().length) marked.set(stay);
}

// Whether MailMind runs read only, as the digest says: null until the digest has said.
export const readOnly = createStore<boolean | null>(null);
export const useReadOnly = () => readOnly.useValue();

// What a move to a folder is about: whose folders it may go to, and the one folder it is in, which it isn't offered.
export interface MoveAsk { account: string; from: string | null }
export const moveAsk = createStore<MoveAsk | null>(null);

// What a command may have moved: the lists (a held list's view hears it, and sends only what moved) and the folders' counts.
// The digest is read as the event of what moved comes.
function readLists(qc: QueryClient) {
  listsChanged(qc, undefined, true);
  again(qc, "folders");
}
// What any other change the page made may have moved, the digest too. While nobody is looking at the tab all of it is
// marked, and read once it is back.
export function readAgain(qc: QueryClient) {
  readLists(qc);
  again(qc, "digest");
}

// A change to mail, asked of the core: what it came to.
export const command = (asked: Command): Promise<CommandDone> => post("/api/command", asked);

// The commands in flight, and what was heard meanwhile that may be of one of them: a mail server's no (`givenBack`), and that
// nothing is left to undo (`undoGone`). It waits for the last to be answered, so nothing says after it that the change was
// made, or offers its Undo.
let inFlight = 0;
let refusal = "";
const undone = new Set<string>();
function sayHeard() {
  if (inFlight) return;
  undone.forEach(withdrawOffer);
  undone.clear();
  if (refusal) toast(refusal);
  refusal = "";
}

// A server's no that came after its command's answer, heard on the event stream, which has the lists read again, and said
// in `words`.
export function givenBack(words: string) {
  refusal = words;
  sayHeard();
}

// What the core did under `group` is all taken back, or was never done, whoever saw to it: its Undo is offered no more.
export function undoGone(group: string) {
  undone.add(group);
  sayHeard();
}

// Ask the core for a change, say what came of it (`done`), or that nothing did (`no`), and have what it may have moved read
// again.
async function ask(qc: QueryClient, asked: Command, done: (came: CommandDone) => void, no: (e: unknown) => void) {
  inFlight++;
  try {
    await command(asked).then(done, no);
  } finally {
    inFlight--;
    sayHeard();
    readLists(qc);
  }
}

// Take rows off the list, ask the server, and say how it went. A no or no answer puts them back, and read only's no says so in
// its own words. `rows` are copies, by `copyId`; `undoLabel` says what an Undo would take back, where one can (`verbAsked`).
export function act(qc: QueryClient, { rows, after, asked, say, undoLabel, fail }: {
  rows: string[];
  after?: Route | null | undefined;
  asked: Extract<Command, { rows: RowName[] }>;
  say: (done: CommandDone) => string;
  undoLabel?: (done: CommandDone) => string;
  fail: (reason: string) => string;
}) {
  const came = undoLabel && verbAsked();
  const leaving = showAhead(qc, rows);
  const was = currentRoute();
  const there = after ? go(after, { replace: true }) : null;
  return ask(qc, asked, (done) => {
    const gone = [...rows, ...done.filed.map(copyId)];
    leaving.taken(gone);
    if (rows.length) unmark(asked.rows);
    unmark(done.filed.map(alone));
    qc.setQueryData<GetAnswers["/api/digest"]>(["digest"], (d) => d && { ...d, items: d.items.filter((x) => !gone.includes(copyId(x))) });
    if (qc.isFetching({ queryKey: ["digest"] })) again(qc, "digest");     // read before this, it would bring them back
    toast(say(done));
    came?.(done.undo_group ? { label: undoLabel!(done), group: done.undo_group } : null);
  }, (e) => {
    leaving.refused();
    came?.("refused");
    toast(readOnlyOr(e, fail(e instanceof Error ? e.message : "")));
    if (there && location.pathname + location.search === there) go(was, { replace: true });   // it stayed, so back to it
  });
}

// A no said with the server's reason, where it gave one.
const because = (couldnt: string) => (reason: string) => `${couldnt}${reason ? `: ${reason}` : ""}`;

// How many of the rows a verb was asked of there was nothing left of, said after what it did to the rest.
const failures = ({ rows_failed }: CommandDone) => (rows_failed ? `, ${rows_failed} failed` : "");

// How many of a selection a verb took, in words: what it did to those, and how many it left.
function ofRows(done: CommandDone, rows: number, said: (n: number) => string): string {
  if (done.rows_failed) return said(rows - done.rows_failed) + failures(done);
  return done.partial ? `${said(rows)} — some messages stayed` : said(rows);
}

// One message, or the conversation its row stands for, filed by a verb. The core takes only the message for junk, never its
// conversation.
export function fileRow(qc: QueryClient, kind: Filing, row: RowName, after: Route | null, from?: "card") {
  const { verb, act: doing } = WORDS[kind];
  const card = from === "card" ? FROM_A_CARD[kind] : undefined;
  return act(qc, {
    rows: [copyId(row.copy)],
    after,
    asked: { command: "file", verb: kind, rows: [row] },
    say: (done) => {
      const said = filedWords(verb, done);
      return card && said === verb ? card.said : said;
    },
    undoLabel: ({ count }) => (count > 1 ? `${verb} ${count}` : card?.undo ?? verb),
    fail: () => `Couldn’t ${doing}`,
  });
}

// One message, or the conversation its row stands for, to a folder of its account's that a person picked.
export function moveRow(qc: QueryClient, to: string, label: string, row: RowName, after: Route | null) {
  return act(qc, {
    rows: [copyId(row.copy)],
    after,
    asked: { command: "move", to, rows: [row] },
    say: (done) => filedWords("Moved", done, label),
    undoLabel: ({ count }) => (count > 1 ? `Moved ${count}` : "Moved"),
    fail: because("Couldn’t move"),
  });
}

// `about` is what is snoozed, one row or every one marked, and `rows` those that leave the list for it.
export function snooze(qc: QueryClient, about: RowName[], when: SnoozeWhen, rows: string[], after: Route | null) {
  return act(qc, {
    rows, after, asked: { command: "snooze", rows: about, when },
    say: (done) => (done.rows_failed ? ofRows(done, about.length, (n) => `Snoozed ${n}`) : "Snoozed"),
    undoLabel: () => "Snoozed",
    fail: because("Couldn’t snooze"),
  });
}

export function unsnooze(qc: QueryClient, about: RowName[], rows: string[], after: Route | null) {
  return act(qc, { rows, after, asked: { command: "unsnooze", rows: about }, say: () => "Unsnoozed", fail: () => "Couldn’t unsnooze" });
}

export function mute(qc: QueryClient, about: RowName, rows: string[], after: Route | null) {
  return act(qc, { rows, after, asked: { command: "mute", rows: [about] }, say: () => "Muted", undoLabel: () => "Muted", fail: because("Couldn’t mute") });
}

export function unmute(qc: QueryClient, about: RowName, rows: string[], after: Route | null) {
  return act(qc, { rows, after, asked: { command: "unmute", rows: [about] }, say: () => "Unmuted", fail: () => "Couldn’t unmute" });
}

export function dismissFollowup(qc: QueryClient, about: RowName, rows: string[], after: Route | null) {
  return act(qc, { rows, after, asked: { command: "dismiss_follow_up", rows: [about] }, say: () => "Dismissed", fail: () => "Couldn’t dismiss" });
}

// Reply later pins the thread in a stack of its own, and doesn't take it off the Inbox as snooze does.
export function replyLater(qc: QueryClient, about: RowName, after: Route | null) {
  return act(qc, { rows: [], after, asked: { command: "reply_later", on: true, rows: [about] }, say: () => "Saved to Reply later", fail: because("Couldn’t save") });
}

export function replyLaterDone(qc: QueryClient, about: RowName, rows: string[], after: Route | null) {
  return act(qc, { rows, after, asked: { command: "reply_later", on: false, rows: [about] }, say: () => "Done", fail: () => "Couldn’t update" });
}

export type BulkVerb = Filing | "read" | "unread" | "star" | "mute";

// A verb on every marked row, as one command, which one z takes back. `stay`: the list goes on holding them after it.
export function bulk(qc: QueryClient, verb: BulkVerb, rows: Row[], nameOf: (r: Row) => RowName, after: Route | null, stay = false) {
  clearMarks();
  const about = rows.map(nameOf), leaving = stay ? [] : rows.map((r) => r.id);
  if (verb === "read" || verb === "unread" || verb === "star") {
    return mark(qc, about, verb === "star" ? "flagged" : "seen", verb !== "unread", {
      done: (done) => ofRows(done, rows.length, (n) => `Updated ${n}`), couldnt: "Couldn’t update",
    });
  }
  if (verb === "mute") {
    const threads = (n: number) => `${n} thread${n === 1 ? "" : "s"}`;
    return act(qc, {
      rows: leaving, after, asked: { command: "mute", rows: about },
      say: (done) => `Muted ${threads(done.count)}${failures(done)}`,
      undoLabel: ({ count }) => `Muted ${count}`,
      fail: () => "Couldn’t mute",
    });
  }
  const said = (n: number) => `${WORDS[verb].verb} ${n}`;
  return act(qc, {
    rows: leaving, after, asked: { command: "file", verb, rows: about },
    say: (done) => ofRows(done, rows.length, said),
    undoLabel: (done) => said(rows.length - done.rows_failed),
    fail: () => `Couldn’t ${WORDS[verb].act}`,
  });
}

// Marked rows of one account to a folder of its own that a person picked.
export function moveMarked(qc: QueryClient, to: string, label: string, rows: Row[], nameOf: (r: Row) => RowName, after: Route | null) {
  clearMarks();
  return act(qc, {
    rows: rows.map((r) => r.id), after, asked: { command: "move", to, rows: rows.map(nameOf) },
    say: (done) => ofRows(done, rows.length, (n) => `Moved ${n} to ${label}`),
    undoLabel: (done) => `Moved ${rows.length - done.rows_failed}`,
    fail: () => "Couldn’t move",
  });
}

// How long an Undo goes unanswered before it is said to be under way: thousands of messages take their server a while.
const UNDOING_MS = 1000;

// Take back what `group` names, or with none the last thing done, whichever of a person's apps did it, and say what came of
// it. Whether it is still there to take back: some of it stayed, or the core couldn't try.
export async function takeBack(qc: QueryClient, group?: string): Promise<boolean> {
  let stays = false;
  const underWay = setTimeout(() => toastUnderWay("Undoing…"), UNDOING_MS);
  try {
    await ask(qc, { command: "undo", ...(group ? { group } : {}) }, ({ failed, undone, waiting_for_full_run: waiting }) => {
      stays = failed > 0;
      toast(!failed ? `${undone || "Action"} undone` : waiting ? undoWaits(failed, waiting) : `${failed} couldn’t be restored — press z to try again`);
      // A move's Undo gives each copy a new uid, so a conversation held from before names copies that are gone.
      qc.removeQueries({ queryKey: ["thread"] });
    }, (e) => {
      const no = refusalOf(e);
      stays = !no?.problem["empty"];
      toast(readOnlyOr(e, no?.problem["empty"] ? "Nothing to undo" : saidOf(e) || "Couldn’t undo"));
    });
  } finally {
    clearTimeout(underWay);
  }
  return stays;
}

// What the float offers to take back, or with none standing the last thing done: a verb still being answered, once it has
// been, and nothing before it where it was refused. What stays to be tried again is offered again, so z asks for that once
// more rather than take back what was done before it.
export async function undo(qc: QueryClient) {
  if (isAnswering() && (await lastRefused())) return;
  const offer = takeOffer();
  if (await takeBack(qc, offer?.group) && offer) offerAgain(offer);
}

// Rows shown marked at once, then asked of the server as one command. How it went is said in `words`. A conversation's row
// reads as read when none of it is unread, and as starred when any of it is: the core marks what makes it so.
function mark(
  qc: QueryClient, rows: RowName[], flag: MailFlag, on: boolean, words: { done: (done: CommandDone) => string; couldnt: string },
) {
  const marked = showAhead(qc, rows.map(({ copy }) => copyId(copy)), flag === "seen" ? { seen: on } : { flagged: on });
  return ask(qc, { command: "flag", flag, on, rows }, (done) => {
    marked.taken();
    toast(words.done(done));
  }, (e) => {
    marked.refused();
    toast(readOnlyOr(e, words.couldnt));
  });
}

export const star = (qc: QueryClient, about: RowName, on: boolean) =>
  mark(qc, [about], "flagged", on, { done: () => (on ? "Starred" : "Unstarred"), couldnt: "Couldn’t star" });

// Opening a message marks it read after a moment on it, so running down a list with j leaves the rest unread.
const DWELL_MS = 1200;
let dwell: ReturnType<typeof setTimeout> | undefined;
export const cancelDwell = () => clearTimeout(dwell);

// What opening a message marks read, on its own: nobody asked for it, so nothing is said of it. Read only would refuse it, so
// it isn't asked, and the row stays as the server has it rather than flicker; nor is it asked before the digest has said
// whether read only is on, as after a reload.
export function markOpenedRead(qc: QueryClient, copy: Copy) {
  if (readOnly.get() !== false) return;
  const marked = showAhead(qc, [copyId(copy)], { seen: true });
  void ask(qc, { command: "opened", rows: [alone(copy)] }, () => marked.taken(), () => marked.refused());
}

export function armDwell(qc: QueryClient, copy: Copy) {
  cancelDwell();
  dwell = setTimeout(() => markOpenedRead(qc, copy), DWELL_MS);
}

// Marked read or unread by a person. On the open row (`open`) the dwell mustn't then take it back.
export function setSeen(qc: QueryClient, about: RowName, seen: boolean, open: boolean) {
  if (open) cancelDwell();
  return mark(qc, [about], "seen", seen, { done: () => (seen ? "Marked read" : "Marked unread"), couldnt: "Couldn’t update" });
}
