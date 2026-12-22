// The mailbox as the app's parts see it: where you are, what the list shows now, and each thing you can do from here.
// The reader's buttons, the keys and the command palette all go through this one set of verbs.
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { GetAnswers } from "../../lib/api/types";
import { currentRoute, go, isVirtual, useRoute, type ListSource, type Opened, type Route } from "../../app/route";
import { pref } from "../../lib/prefs";
import { createStore, store, stored } from "../../lib/store";
import type { MailTab, RowName, SnoozeWhen } from "../../lib/contract";
import { alone, conversationOf, copyId, copyOf, sameCopy, type Copy } from "../../lib/copy";
import { toast } from "../../lib/toast";
import { openSettings } from "../../lib/settingsOpen";
import * as actions from "./actions";
import { useDigest, useEveryAccountsFolders, useFolders, useMessages, useViews, warmBody } from "./data";
import { endOf } from "./listView";
import { folderTitle, inTab, sameRow, type InboxTab, type Row } from "./rows";

function initialTab(): InboxTab {
  const saved = stored("mm_inbox_tab");
  return saved === "all" || saved === "unread" ? saved : "needs";
}
const DIGEST_TITLE = { needs: "Needs you", tidy: "Safe to file" };
const LANE_TITLE = { feed: "Feed", papertrail: "Paper Trail" };
const inboxTab = createStore<InboxTab>(initialTab());
// The tab of the core's each Inbox tab holds its list to.
const ONLY: Record<InboxTab, MailTab> = { needs: "needs_you", all: "everything", unread: "unread" };
const grouping = pref("conversations");
// The conversation that last went on under another id, and the id it had as it opened. A store, as the route is one: a render
// that has the new id has this too.
const joined = createStore<{ account: string; id: string; was: string } | null>(null);

export function setInboxTab(tab: InboxTab) {
  inboxTab.set(tab);
  store("mm_inbox_tab", tab);
}

export const setGrouping = (on: boolean) => grouping.set(on);

export function useMailbox() {
  const qc = useQueryClient();
  const { source, opened, brief } = useRoute();
  const digest = useDigest();
  const accounts = digest.data?.accounts ?? [];
  const aliases = digest.data?.aliases ?? {};
  const grouped = grouping.useValue();
  const tab = inboxTab.useValue();
  const marked = actions.marked.useValue();

  const searching = source?.kind === "search";
  const allInboxes = source?.kind === "allInboxes";
  const across = source?.kind === "across";
  const folder = source?.kind === "folder" || source?.kind === "across" ? source.folder : allInboxes ? "INBOX" : "";
  const inInbox = allInboxes || folder.toUpperCase() === "INBOX";
  const openCopy: Copy | null = opened ? copyOf(opened) : null;
  const openId = openCopy ? copyId(openCopy) : null;
  // What is open, as a command names it: a conversation whole, a message by its copy alone.
  const openName: RowName | null = !opened ? null
    : opened.kind === "thread" ? conversationOf(opened, opened.account, opened.id) : alone(opened);
  // The Inbox's tabs are views of their own, which hold the row open in the reader where it stands.
  const list = useMessages(source, grouped, inInbox && !searching ? ONLY[tab] : null, openName);
  const account = source?.kind === "folder" ? source.account : source?.kind === "search" && source.account ? source.account : allInboxes || across ? undefined : accounts[0];
  const { data: folderData } = useFolders(account);
  const everyFolder = useEveryAccountsFolders(accounts);

  const all = list.rows;
  const rows = inInbox && !searching ? inTab(all, tab, openId) : all;
  // The row open, as the page holds it, or as it last held it where a held list let go of it as it scrolled on: the reader
  // keeps its place in the list, and j and k walk on from there.
  const heldOpen = openId === null ? undefined : all.find((r) => r.id === openId);
  const [lastOpen, setLastOpen] = useState<Row | null>(null);
  if (heldOpen && heldOpen !== lastOpen) setLastOpen(heldOpen);
  const letGo = (r: Row) => list.held !== null && r.at !== undefined && (r.at < list.held.first || r.at >= endOf(list.held));
  const away = lastOpen && lastOpen.id === openId && !list.gone.has(lastOpen.id) && letGo(lastOpen) ? lastOpen : undefined;
  const openRow = heldOpen ?? away;
  // The row what is open has here, or the last it had: a message read alone has none once more of its conversation comes.
  const rowRead = openRow ?? (lastOpen?.id === openId ? lastOpen : undefined);
  // What is marked, as the list has it now and in its order, then any marked a held list let go of as it scrolled on, as they
  // were when marked. One missing from where the page still holds the list has left it, unless it is a conversation and the
  // page doesn't hold the list's top, where the mail that came in it takes it.
  const goneUp = (was: Row) => was.whole && (list.held?.first ?? 0) > 0;
  const markedRows = [...all.filter((r) => marked.some((was) => sameRow(was, r))),
    ...marked.filter((was) => !list.gone.has(was.id) && !all.some((r) => sameRow(was, r)) && (letGo(was) || goneUp(was)))];
  const marks = new Set(markedRows.map((r) => r.id));
  const views = useViews().data?.views ?? [];

  // The next two rows' bodies, so moving down shows them at once. The server skips one it would have to wait for.
  const at = rows.findIndex((r) => r.id === openId);
  const nextTwo = openId === null || at < 0 ? [] : rows.slice(at + 1, at + 3);
  const nextTwoNow = nextTwo.map((r) => r.id).join("\n");   // by value: the array itself is new each render
  const prefetchNext = useEffectEvent(() => {
    for (const r of nextTwo) void warmBody(r);
  });
  useEffect(() => prefetchNext(), [nextTwoNow]);

  // The conversation being read, if what's open is part of one: a search can be held to it.
  const conversation = opened?.kind === "thread" ? { id: opened.id, account: opened.account }
    : openRow?.threadId ? { id: openRow.threadId, account: openRow.account } : null;
  // A row that stands for its whole conversation opens as one, and a verb on it takes all of it. The lists that aren't
  // folders hold a conversation a row whatever the person chose, so without grouping theirs are messages too.
  const isWhole = (r: Row) => grouped && r.whole;
  const nameOf = (r: Row): RowName => (isWhole(r) ? conversationOf(r, r.account, r.threadId) : alone(r));
  const opening = (r: Row): Opened =>
    isWhole(r) ? { kind: "thread", id: r.threadId, account: r.account, ...copyOf(r) } : { kind: "message", ...copyOf(r) };
  const open = (r: Row) => go({ source, opened: opening(r) }, { replace: Boolean(opened) });
  const close = () => go({ source, opened: null });
  // A copy named from elsewhere (the brief, a to-do): a conversation in this list opens as one, anything else as the message.
  const openAny = (copy: Copy) => {
    const r = all.find((x) => x.id === copyId(copy));
    if (r) open(r);
    else go({ source, opened: { kind: "message", ...copyOf(copy) } }, { replace: Boolean(opened) });
  };
  const openNamed = (copy: Copy, account: string, thread: string | null | undefined) =>
    go({ source, opened: thread ? { kind: "thread", id: thread, account, ...copyOf(copy) } : { kind: "message", ...copyOf(copy) } });

  // A draft saved again is a new copy, and one discarded is gone: don't stay on a copy the list no longer has.
  const inDrafts = folderData?.folders?.some((f) => f.name === folder && f.role === "drafts") ?? false;
  const settled = list.isSuccess && !list.isFetching;
  const copyGone = inDrafts && settled && opened?.kind === "message" && !all.some((r) => sameCopy(r, opened));
  // Where the copy open last stood in a held list: one the page let go of as the list scrolled on is not gone, and one
  // that stood past the last row is, where the page holds the list's end.
  const openAt = useRef<{ id: string | null; at: number | null }>({ id: null, at: null });
  const movedOff = useRef(new Set<string>());     // the copies gone that it moved off: come back to by Back, it moves off them again
  useEffect(() => {
    if (openAt.current.id !== openId) openAt.current = { id: openId, at: null };
    if (openRow?.at !== undefined) openAt.current.at = openRow.at;
  }, [openId, openRow?.at]);
  const moveOffGoneCopy = useEffectEvent(() => {
    const held = list.held, at = openAt.current.at;
    const end = held ? endOf(held) : 0;
    const again = openId !== null && movedOff.current.has(openId);
    if (!again && held && (at === null || at < held.first || (at >= end && end < held.total))) return;
    if (openId !== null) movedOff.current.add(openId);
    go({ source, opened: rows[0] ? opening(rows[0]) : null }, { replace: true, unasked: true });
  });
  useEffect(() => {
    if (copyGone) moveOffGoneCopy();   // once, as it goes: a list refreshing after that must not send you anywhere
  }, [copyGone]);

  // A conversation's row is its latest message in the list: mail that arrives in the one being read, or its latest filed,
  // makes that row another message's, and the page goes with it, so the row stays chosen and j, k and filing go on from it.
  // Only to a row in the folder it was opened in, which is what filing it takes: opened from a to-do over the list of
  // another folder, it isn't that folder's messages of it a person has in front of them.
  const following = opened?.kind === "thread" && grouped && !searching && !heldOpen
    ? all.find((r) => r.account === opened.account && r.threadId === opened.id && r.folder === opened.folder) : undefined;
  const follow = useEffectEvent(() => {
    if (following && opened?.kind === "thread") go({ source, opened: { ...opened, ...copyOf(following) } }, { replace: true, unasked: true });
  });
  const followingId = following?.id;
  useEffect(() => {
    if (followingId) follow();
  }, [followingId]);
  // The conversation being read goes on under another id: mail that arrived joined it to another. `openedAs` names what is
  // open for as long as it is: a message by its copy, a conversation by the id it had as it opened.
  const under = joined.useValue();
  const opensUnder = opened?.kind !== "thread" ? null : under?.account === opened.account && under.id === opened.id ? under.was : opened.id;
  const openedAs = opened?.kind === "thread" ? JSON.stringify([opened.account, opensUnder]) : openId;
  const goOnUnder = (id: string) => {
    if (opened?.kind !== "thread" || opensUnder === null) return;
    joined.set({ account: opened.account, id, was: opensUnder });
    go({ source, opened: { ...opened, id } }, { replace: true, unasked: true });
  };

  // On a desktop a folder opens on its first message, as the Inbox opens on the brief. A phone stays on the list. Once per
  // list, so a message you closed stays closed, and not over a message already open.
  const sourceNow = JSON.stringify(source), hasFirst = Boolean(rows[0]);
  const stillReading = list.syncing;
  const openFirst = useEffectEvent(() => {
    if (opened || (source?.kind !== "folder" && source?.kind !== "across") || inInbox || source.folder === "__screener__" || !rows[0]) return;
    if (!matchMedia("(max-width:820px)").matches) go({ source, opened: opening(rows[0]) }, { replace: true });
  });
  const openedFirstOf = useRef<string | null>(null);
  useEffect(() => {
    if (!list.isSuccess || openedFirstOf.current === sourceNow || (!hasFirst && stillReading)) return;
    openedFirstOf.current = sourceNow;
    openFirst();
  }, [list.isSuccess, sourceNow, hasFirst, stillReading]);

  // The rows on each side of what is open, as they last stood: j, k and filing go on from them once its own row is none the
  // page holds (filed elsewhere, or a conversation's gone to the top of a long list by what came in it).
  const sides = useRef<{ of: string | null; next?: string; before?: string }>({ of: null });
  const openPlace = rows.findIndex((r) => r.id === openId);
  const nextId = rows[openPlace + 1]?.id, beforeId = rows[openPlace - 1]?.id;
  useEffect(() => {
    if (openPlace >= 0) sides.current = { of: openedAs, next: nextId, before: beforeId };
  }, [openPlace, openedAs, nextId, beforeId]);
  const beside = (by: number): Row | undefined => {
    if (openedAs === null || sides.current.of !== openedAs) return undefined;
    const id = by > 0 ? sides.current.next : sides.current.before;
    return id === undefined ? undefined : rows.find((r) => r.id === id);
  };

  // Where to go once the copies `ids` leave the list: on to the next, if what you were reading is among them.
  const afterLeaving = (ids: string[]): Route | null => {
    if (openId === null || !ids.includes(openId)) return null;
    const i = openPlace;
    if (i < 0) {
      const next = [beside(1), beside(-1)].find((r) => r && !ids.includes(r.id));
      return { source, opened: next ? opening(next) : null };
    }
    const left = rows.filter((r) => !ids.includes(r.id) || r.id === openId);
    const at = left.findIndex((r) => r.id === openId);
    const next = i >= 0 ? (left[at + 1] ?? left[at - 1]) : undefined;
    return { source, opened: next ? opening(next) : null };
  };

  // The same once the marked rows `going` leave: what you were reading may be among them by another message of its conversation.
  const afterMarked = (going: Row[]) => {
    const ids = going.map((r) => r.id);
    return afterLeaving(rowRead && going.some((r) => sameRow(r, rowRead)) ? [...ids, rowRead.id] : ids);
  };

  const showBrief = () => go({ source, opened: null, brief: true });
  // Where j and k start with nothing of the list open: its first row, or of a held list the first it shows.
  const shownFirst = () => (list.held ? Math.max(0, rows.findIndex((r) => (r.at ?? 0) >= list.held!.asked.first)) : 0);
  const move = (by: number) => {
    const i = rows.findIndex((r) => r.id === openId), from = openRow?.at;
    const atTop = i >= 0 ? i === 0 && (rows[0]?.at ?? 0) === 0 : from === 0;
    if (by < 0 && atTop && inInbox && !searching) return showBrief();     // above the first row is the brief
    const held = list.held, next = i >= 0 ? rows[i + by] : undefined;
    if (held && !next && from !== undefined) {
      // The next row of a held list is one the page doesn't hold now: its window is shown, and it opens once it is in,
      // unless something else was opened meanwhile.
      const want = from + by;
      if (want < 0 || want >= held.total) return;
      const there = rows.find((r) => r.at === want);
      if (there) return open(there);
      void list.rowAt(want).then((r) => {
        const now = currentRoute();
        if (r && now.opened && copyId(copyOf(now.opened)) === openId && JSON.stringify(now.source) === sourceNow) open(r);
      });
      return;
    }
    const target = next ?? (i < 0 ? beside(by) : undefined) ?? rows[i < 0 ? shownFirst() : Math.max(0, Math.min(rows.length - 1, i + by))];
    if (target) open(target);
  };
  const moveUnread = (by: number) => {
    const i = rows.findIndex((r) => r.id === openId);
    for (let j = i + by; j >= 0 && j < rows.length; j += by) {
      if (!rows[j]!.seen) {
        open(rows[j]!);
        return true;
      }
    }
    return false;
  };

  // What a reply answers: the message, or the conversation's latest that isn't yours, as the copy the list or the thread has.
  const replyTo = (): Copy | null => {
    if (opened?.kind !== "thread") return openCopy;
    const t = qc.getQueryData<GetAnswers["/api/thread"]>(["thread", opened.account, opened.id]);
    const latest = t?.items.find((x) => x.key === t.reply_key);
    return latest ? copyOf(latest) : null;
  };

  const file = (row: RowName, kind: actions.Filing, from?: "card") => {
    void actions.fileRow(qc, kind, row, afterLeaving([copyId(row.copy)]), from);
  };
  const fileOpen = (kind: actions.Filing) => {
    if (openName) file(openName, kind);
  };
  // What is snoozed or muted is off the list at once, but where it goes on holding such mail, as a search does what is
  // muted: its row stays then, and the reader.
  const keeps = (aside: "snoozed" | "muted") => list.held?.leavesOut[aside] === false;
  const bulk = (verb: actions.BulkVerb) => {
    const stay = verb === "mute" && keeps("muted");
    void actions.bulk(qc, verb, markedRows, nameOf, stay ? null : afterMarked(markedRows), stay);
  };

  // Whose folders a move may go to: what is marked, all of one account, or what is open, whichever list it came from.
  const askMove = () => {
    if (markedRows.length) {
      const whose = new Set(markedRows.map((r) => r.account)), from = new Set(markedRows.map((r) => r.folder));
      if (whose.size > 1) return toast("Those are in different accounts — mark one account’s mail to move it");
      actions.moveAsk.set({ account: markedRows[0]!.account, from: from.size === 1 ? markedRows[0]!.folder : null });
      return;
    }
    if (openCopy === null) return;
    const account = openRow?.account ?? (opened?.kind === "thread" ? opened.account : qc.getQueryData<{ account: string }>(["body", openCopy.key, openCopy.folder, openCopy.uid])?.account);
    if (account) actions.moveAsk.set({ account, from: openCopy.folder });
  };
  const moveTo = (to: string, label: string) => {
    if (markedRows.length) {
      const going = markedRows.filter((r) => r.folder !== to);
      void actions.moveMarked(qc, to, label, going, nameOf, afterMarked(going));
    } else if (openName) void actions.moveRow(qc, to, label, openName, afterLeaving([copyId(openName.copy)]));
  };

  // A verb on what is open, whose row `leaves` the list for it, and the reader moves on.
  const onOpen = (run: (about: RowName, rows: string[], after: Route | null) => void, leaves = true) => {
    if (!openName || openId === null) return;
    run(openName, leaves ? [openId] : [], leaves ? afterLeaving([openId]) : null);
  };
  const nextAfterOpen = (): Route | null => {
    if (opened?.kind === "thread") return null;
    const i = rows.findIndex((r) => r.id === openId), next = rows[i + 1] ?? rows[i - 1];
    return i >= 0 && next && next.id !== openId ? { source, opened: opening(next) } : null;
  };

  return {
    qc,
    source,
    opened,
    briefAsked: Boolean(brief),
    accounts,
    aliases,
    account,
    digest: digest.data,
    digestFailed: digest.isLoadingError,
    retryDigest: () => void digest.refetch(),
    grouped,
    tab,
    list,
    folder,
    folders: folderData,
    everyFolder,
    searching,
    allInboxes,
    inInbox,
    all,
    rows,
    views,
    openCopy,
    openName,
    openId,
    openedAs,
    openRow,
    conversation,
    marks,
    markedRows,
    title: allInboxes ? "Inbox" : source?.kind === "documents" ? "Documents" : source?.kind === "search" ? (source.lane ? LANE_TITLE[source.lane] : "Search") : source?.kind === "digest" ? (source.list === "topic" ? source.label : DIGEST_TITLE[source.list]) : folderTitle(folder, folderData?.folders),
    held: list.held,
    // Where the row open is in its list, and how many rows its view says the list holds.
    place: list.held && openRow?.at !== undefined ? { at: openRow.at, of: list.held.total } : null,
    isWhole,
    nameOf,
    open,
    openAny,
    openNamed,
    goOnUnder,
    showBrief,
    openSettings: () => openSettings(),
    close,
    move,
    moveUnread,
    file,
    fileOpen,
    bulk,
    askMove,
    moveTo,
    replyTo,
    undo: () => void actions.undo(qc),
    mark: () => {
      if (rowRead) actions.toggleMark(rowRead);
    },
    star: () => {
      if (openRow && openName) void actions.star(qc, openName, !openRow.flagged);
    },
    starRow: (r: Row) => void actions.star(qc, nameOf(r), !r.flagged),
    seenRow: (r: Row) => void actions.setSeen(qc, nameOf(r), !r.seen, r.id === openId),
    unread: () => {
      if (openName) void actions.setSeen(qc, openName, false, true);
    },
    mute: () => onOpen((it, r, a) => void actions.mute(qc, it, r, a), !keeps("muted")),
    unmute: () => onOpen((it, r, a) => void actions.unmute(qc, it, r, a)),
    dismissFollowup: () => onOpen((it, r, a) => void actions.dismissFollowup(qc, it, r, a)),
    replyLater: () => {
      if (openName) void actions.replyLater(qc, openName, nextAfterOpen());
    },
    replyLaterDone: () => onOpen((it, r, a) => void actions.replyLaterDone(qc, it, r, a)),
    // From a card on the brief, or a to-do, it leaves that at once whatever the list behind holds.
    snooze: (about: RowName[], when: SnoozeWhen, from?: "card") => {
      // The conversation open may show in the list by another of its messages than when the menu opened.
      const ids = keeps("snoozed") && from !== "card" ? [] : about.map(({ copy, conversation }) =>
        (opened?.kind === "thread" && conversation?.thread_id === opened.id && openId !== null ? openId : copyId(copy)));
      void actions.snooze(qc, about, when, ids, afterLeaving(ids));
      actions.unmark(about);
    },
    unsnooze: () => onOpen((it, r, a) => void actions.unsnooze(qc, [it], r, a)),
    goToFolder: (name: string) => {
      if ((allInboxes || across) && isVirtual(name)) return go({ source: { kind: "across", folder: name }, opened: null });
      const acct = account ?? accounts[0];
      if (acct) go({ source: { kind: "folder", account: acct, folder: name } as ListSource, opened: null });
    },
    search: (q: string) => go({ source: { kind: "search", q, account: account ?? "" }, opened: null }),
  };
}

export type Mailbox = ReturnType<typeof useMailbox>;
