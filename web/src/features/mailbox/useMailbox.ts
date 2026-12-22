// The mailbox as the app's parts see it: where you are, what the list shows now, and each thing you can do from here.
// The reader's buttons, the keys and the command palette all go through this one set of verbs.
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { AnyOf, GetAnswers, ViewTab } from "../../lib/api/types";
import { currentRoute, go, isVirtual, useRoute, type ListSource, type Opened, type Route } from "../../app/route";
import { pref } from "../../lib/prefs";
import { createStore, store, stored } from "../../lib/store";
import { copyId, copyOf, sameCopy, type Copy } from "../../lib/copy";
import { toast } from "../../lib/toast";
import { openSettings } from "../../lib/settingsOpen";
import * as actions from "./actions";
import { useDigest, useEveryAccountsFolders, useFolders, useMessages, useViews, warmBody } from "./data";
import { folderTitle, inTab, isConversation, type InboxTab, type Row } from "./rows";

function initialTab(): InboxTab {
  const saved = stored("mm_inbox_tab");
  return saved === "all" || saved === "unread" ? saved : "needs";
}
const DIGEST_TITLE = { needs: "Needs you", tidy: "Safe to file" };
const LANE_TITLE = { feed: "Feed", papertrail: "Paper Trail" };
const inboxTab = createStore<InboxTab>(initialTab());
// The view each Inbox tab holds its list to (`HeldList.only`).
const ONLY: Record<InboxTab, ViewTab> = { needs: "needs_you", all: "everything", unread: "unread" };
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
  const hidden = actions.filing.useValue();
  const marks = actions.marked.useValue();

  const searching = source?.kind === "search";
  const allInboxes = source?.kind === "allInboxes";
  const across = source?.kind === "across";
  const folder = source?.kind === "folder" || source?.kind === "across" ? source.folder : allInboxes ? "INBOX" : "";
  const inInbox = allInboxes || folder.toUpperCase() === "INBOX";
  const openCopy: Copy | null = opened ? copyOf(opened) : null;
  const openId = openCopy ? copyId(openCopy) : null;
  // The Inbox's tabs are views of their own, which hold the copy open in the reader where it stands.
  const list = useMessages(source, grouped, inInbox && !searching ? ONLY[tab] : null,
    opened?.kind === "thread" ? { ...copyOf(opened), account: opened.account, thread: opened.id } : openCopy);
  const account = source?.kind === "folder" ? source.account : source?.kind === "search" && source.account ? source.account : allInboxes || across ? undefined : accounts[0];
  const { data: folderData } = useFolders(account);
  const everyFolder = useEveryAccountsFolders(accounts);

  const all = list.rows.filter((r) => !hidden.has(r.id));
  const rows = inInbox && !searching ? inTab(all, tab, openId) : all;
  // The row open, as the page holds it, or as it last held it where a held list let go of it as it scrolled on: the reader
  // keeps its place in the list, and j and k walk on from there.
  const heldOpen = openId === null ? undefined : all.find((r) => r.id === openId);
  const [lastOpen, setLastOpen] = useState<Row | null>(null);
  if (heldOpen && heldOpen !== lastOpen) setLastOpen(heldOpen);
  const away = list.held && lastOpen && lastOpen.id === openId && !hidden.has(lastOpen.id) && lastOpen.at !== undefined
    && (lastOpen.at < list.held.first || lastOpen.at >= list.held.first + list.held.count) ? lastOpen : undefined;
  const openRow = heldOpen ?? away;
  // What is marked, in the list's order, then any marked a held list let go of as it scrolled on, as they were when marked.
  // One missing from where the page still holds the list has left it.
  const letGo = (r: Row) => list.held !== null && r.at !== undefined && (r.at < list.held.first || r.at >= list.held.first + list.held.count);
  const markedRows = [...all.filter((r) => marks.has(r.id)),
    ...[...marks].filter((id) => !hidden.has(id) && !all.some((r) => r.id === id)).flatMap((id) => actions.markedRow(id) ?? []).filter(letGo)];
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
  const isWhole = (r: Row) => !searching && isConversation(r, grouped, r.folder);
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
    const end = held ? held.first + held.count : 0;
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
  // Where the row open is in its list, and how many the list holds: a held list counts them all, its view says.
  const placeOf = (r: Row | undefined) => {
    if (!r) return null;
    if (list.held && r.at !== undefined) return { at: r.at, of: list.held.total };
    const at = rows.findIndex((x) => x.id === r.id);
    return at < 0 ? null : { at, of: rows.length };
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

  // What a verb on the open thing is about. A conversation is named whole; a message by its copy.
  const target = (): actions.OneTarget | null => {
    if (!opened) return null;
    if (opened.kind === "thread") return { account: opened.account, thread_id: opened.id };
    return copyOf(opened);
  };
  const muteTarget = (): actions.OneTarget | null => {
    if (!opened) return null;
    if (opened.kind === "thread") return { account: opened.account, thread_id: opened.id };
    return { ...copyOf(opened), thread_id: openRow?.threadId || null };
  };

  // What a reply answers: the message, or the conversation's latest that isn't yours, as the copy the list or the thread has.
  const replyTo = (): Copy | null => {
    if (opened?.kind !== "thread") return openCopy;
    const t = qc.getQueryData<AnyOf<GetAnswers["/api/thread"]>>(["thread", opened.account, opened.id]);
    const latest = t?.items.find((x) => x.key === t.reply_key);
    return latest ? copyOf(latest) : null;
  };

  const wholeOf = (r: Copy & Partial<Row>) => (opened?.kind === "thread" && sameCopy(opened, r) ? true : "threadId" in r ? isWhole(r as Row) : false);
  const file = (r: Copy & Partial<Row>, kind: actions.Filing, from?: "card") => {
    void actions.fileRow(qc, kind, copyOf(r), wholeOf(r), afterLeaving([copyId(r)]), from);
  };
  const fileOpen = (kind: actions.Filing) => {
    if (openCopy !== null) file(openRow ?? openCopy, kind);
  };
  const bulk = (verb: actions.BulkVerb) => void actions.bulk(qc, verb, markedRows, isWhole, afterLeaving(markedRows.map((r) => r.id)));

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
      void actions.moveMarked(qc, to, label, going, isWhole, afterLeaving(going.map((r) => r.id)));
    } else if (openCopy !== null) {
      const r = openRow ?? openCopy;
      void actions.moveRow(qc, to, label, copyOf(r), wholeOf(r), afterLeaving([copyId(r)]));
    }
  };

  const onOpen = (run: (t: actions.OneTarget, rows: string[], after: Route | null) => void, get = target) => {
    const t = get();
    if (t && openId !== null) run(t, [openId], afterLeaving([openId]));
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
    openId,
    openedAs,
    openRow,
    conversation,
    marks,
    markedRows,
    title: allInboxes ? "Inbox" : source?.kind === "documents" ? "Documents" : source?.kind === "search" ? (source.lane ? LANE_TITLE[source.lane] : "Search") : source?.kind === "digest" ? (source.list === "topic" ? source.label : DIGEST_TITLE[source.list]) : folderTitle(folder, folderData?.folders),
    held: list.held,
    place: placeOf(openRow),
    isWhole,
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
    target,
    replyTo,
    undo: () => void actions.undo(qc),
    star: () => {
      if (openRow) void actions.setStar(qc, openRow);
    },
    starRow: (r: Row) => void actions.starRow(qc, r, isWhole(r)),
    seenRow: (r: Row) => void actions.seenRow(qc, r, isWhole(r), r.id === openId),
    unread: () => {
      if (openCopy !== null) void actions.markUnread(qc, openCopy);
    },
    mute: () => onOpen((t, r, a) => void actions.mute(qc, t, r, a), muteTarget),
    unmute: () => onOpen((t, r, a) => void actions.unmute(qc, t, folder === "__muted__" ? r : [], folder === "__muted__" ? a : null), muteTarget),
    dismissFollowup: () => onOpen((t, r, a) => void actions.dismissFollowup(qc, t, r, a), muteTarget),
    replyLater: () => {
      const t = muteTarget();
      if (t) void actions.replyLater(qc, t, nextAfterOpen());
    },
    replyLaterDone: () => onOpen((t, r, a) => void actions.replyLaterDone(qc, t, r, a), muteTarget),
    snooze: (t: actions.Target, when: actions.Snoozing, asked: string[]) => {
      // The conversation open may show in the list by another of its messages than when the menu opened.
      const ids = "thread_id" in t && opened?.kind === "thread" && t.thread_id === opened.id && openId !== null ? [openId] : asked;
      void actions.snooze(qc, t, when, ids, afterLeaving(ids));
      actions.clearMarks();
    },
    unsnooze: () => onOpen((t, r, a) => void actions.unsnooze(qc, t, r, a)),
    goToFolder: (name: string) => {
      if ((allInboxes || across) && isVirtual(name)) return go({ source: { kind: "across", folder: name }, opened: null });
      const acct = account ?? accounts[0];
      if (acct) go({ source: { kind: "folder", account: acct, folder: name } as ListSource, opened: null });
    },
    search: (q: string) => go({ source: { kind: "search", q, account: account ?? "" }, opened: null }),
  };
}

export type Mailbox = ReturnType<typeof useMailbox>;
