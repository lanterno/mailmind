// What the mailbox reads, and when it reads it again. The event stream says what changed (app/realtime.ts); a query
// refetches in place, so the row you are on and what you were reading stay put.
import { useEffect, useEffectEvent } from "react";
import { useQuery, useQueryClient, type Query, type QueryClient, useQueries } from "@tanstack/react-query";
import { get, refusalOf } from "../../lib/api/client";
import type { GetAnswers, SearchScope } from "../../lib/api/types";
import { isVirtual, sourceKey, type ListSource } from "../../app/route";
import { pref } from "../../lib/prefs";
import { copyId, copyQuery, type Copy } from "../../lib/copy";
import type { MailList, MailTab, RowName, RowsShown } from "../../lib/contract";
import { asShown, moment, showsAheadOf, useShown } from "./ahead";
import { GONE, QUIET, changesOf, holdsOpen, openHeld, taken, windowOf, type Held } from "./listView";
import type { Row } from "./rows";

const q = encodeURIComponent;

export const useDigest = () => useQuery({
  queryKey: ["digest"],
  queryFn: () => get("/api/digest"),
  refetchInterval: (q) => (q.state.status === "error" ? 5000 : false),     // the first read failed: the server may be starting
});

// A Gmail account's own labels: its lanes in the rail. Any other account has none.
export const useLabels = (account: string | undefined) =>
  useQuery({ queryKey: ["labels", account], queryFn: () => get(`/api/labels?account=${q(account!)}`), enabled: Boolean(account), staleTime: 60_000 });

export const useFolders = (account: string | undefined) =>
  useQuery({ queryKey: ["folders", account], queryFn: () => get(`/api/folders?account=${q(account!)}`), enabled: Boolean(account) });

// Snoozed, Muted, Waiting and Reply later counted over every account, for the rail on All inboxes.
export const useFoldersAcross = (wanted: boolean) =>
  useQuery({ queryKey: ["folders", "__across__"], queryFn: () => get("/api/folders/across"), enabled: wanted });

// Search all your accounts or the one you're on, kept across reloads. With no account in mind, all of them.
export type { SearchScope };
export const searchScope = pref("search_scope");
export const setSearchScope = (s: SearchScope) => searchScope.set(s);

// The lists that aren't folders, by the name the page gives each as its folder.
const MARKED = { __snoozed__: "snoozed", __muted__: "muted", __waiting__: "waiting", __replylater__: "reply_later" } as const;

// Every list is held as the core's view: a real folder, or every account's Inbox (newest first, from what is stored: an
// account that's away leaves the rest in place, and the sync pill and the account alert speak for it), held to an Inbox tab
// where it is one; a view that isn't a folder, of one account or every one; a search, in every account or the one you're
// on as `scope` says (always that one for a conversation's), a lane's leaving out the Trash and Junk; and the brief's
// lists. Documents and the Screener list on their own, and nowhere to be lists nothing.
export function heldListOf(source: ListSource | null, grouped: boolean, only: MailTab | null, scope: SearchScope = "all"): MailList | null {
  const tab = only ? { only } : {};
  switch (source?.kind) {
    case "folder":
      if (isVirtual(source.folder)) return { kind: MARKED[source.folder], ...(source.account ? { account: source.account } : {}) };
      return source.account && !source.folder.startsWith("__") ? { kind: "folder", account: source.account, folder: source.folder, grouped, ...tab } : null;
    case "allInboxes":
      return { kind: "inboxes", grouped, ...tab };
    case "across":
      return { kind: MARKED[source.folder] };
    case "search": {
      const here = source.account && (source.thread || scope === "account") ? { account: source.account } : {};
      return { kind: "search", q: source.q, ...here, ...(source.thread ? { thread: source.thread } : {}), lane: Boolean(source.lane) };
    }
    case "digest":
      return source.list === "topic" ? { kind: "topic", label: source.label } : { kind: source.list === "needs" ? "needs_you" : "safe_to_file" };
    default:
      return null;
  }
}

// What a held list shows first, before it has said what it shows: its top.
const FIRST: RowsShown = { first: 0, count: 50 };
// The window each held list last asked for, by its query's key: where it opens again when what it holds changed.
const wanted = new Map<string, RowsShown>();
// The held lists asking for a window now, each until the last window asked of it is in: one at a time each, so each batch is
// taken on the rows the one before left.
const asking = new Map<string, Promise<void>>();
// The held lists a move (j, k, Next, Previous) asked a window of, each until that window is in: what the list says it shows
// meanwhile is let be, as the list stands where the move left it, and says it again once the rows it moved to come.
const moving = new Set<string>();

// A list left for another forgets where it was scrolled, each of its tabs: come back to, it opens at its top, on its first
// message, and what its cache holds of a window further down is let go rather than shown first.
function forgetScrolled(qc: QueryClient, list: readonly unknown[]) {
  const whole = JSON.stringify(list), prefix = whole.slice(0, -1);
  for (const k of [...wanted.keys()]) if (k === whole || k.startsWith(`${prefix},`)) wanted.delete(k);
  qc.removeQueries({ queryKey: list, predicate: (query) => {
    const d = query.state.data as Held | undefined;
    return d !== undefined && d.first > 0;
  } });
}

// The held lists whose view is to hear that its list may have changed, by their query's key, and the list and the copy open
// in the reader each is shown with now, which a tab's view, or a search's, holds where it stands as it hears a change, and
// which a tab opens again with where its view is gone.
const heard = new Set<string>();
const openers = new Map<string, { list: MailList; kept: RowName | null }>();

// Show the window `want` of the held list at `key`: the batch its view sends taken on the rows the page holds as it lands,
// or the list opened again there. A window asked while another is on its way waits for it, and only the last asked meanwhile
// goes; each ask is done once that one is in. A list not open yet opens at the last one asked. One a move asks for (`move`)
// isn't taken over by what the list says it shows while it is on its way.
function showWindow(qc: QueryClient, key: readonly unknown[], list: MailList, kept: RowName | null, want: RowsShown, move = false): Promise<void> {
  const k = JSON.stringify(key);
  if (move) moving.add(k);
  else if (moving.has(k)) return asking.get(k) ?? Promise.resolve();
  wanted.set(k, want);
  openers.set(k, { list, kept });
  return ask(qc, key, k);
}

// Have the view of the held list at `key` hear that its list may have changed: it sends only what moved of the rows the page
// holds, taken in turn with the windows asked of it, so each batch is taken on the rows the one before left.
export function hearChange(qc: QueryClient, key: readonly unknown[]): Promise<void> {
  const k = JSON.stringify(key);
  heard.add(k);
  return ask(qc, key, k);
}

// Whether nobody is looking at the tab. It reads nothing then: what changed is marked, and read once the tab is back.
const unwatched = () => typeof document !== "undefined" && document.hidden;

// Have what the page reads under `key` read again where it is on screen. `gone`: an account removed, whose own the server no
// longer answers for, so it isn't read again.
export const again = (qc: QueryClient, key: string, gone?: string) => void qc.invalidateQueries({
  queryKey: [key], refetchType: unwatched() ? "none" : "active", predicate: (query) => !gone || !query.queryKey.includes(gone),
});

// When the lists were last told of a change (`moment`): one being opened meanwhile may have been read before it, and its
// view hears it once it is open.
let told = 0;

// Whether a held list hears of a change from its view: one still reading its folder is opened again, as only an opening says
// how that goes, and so is one that has no view.
const hears = (d: Held, asked = false) => !d.syncing && !d.catchingUp && !d.error && !(asked && d.syncFailed);

// What the lists show may have changed (the event stream said so, or the page changed mail itself): a held list on screen
// hears it from its view, which sends only what moved, and the rest are read again, as are held lists still reading their
// folder (opened again, they say how that went) and any list while nobody is looking at the tab, which is read once the tab
// is back. `gone`: an account removed, whose own lists the server no longer answers for, so they aren't read again. `asked`:
// a person's own change, not the event stream's word, for which a list whose folder couldn't be read is opened again, which
// tries it once more: told by the stream, it would be asked again for as long as its server says no.
export function listsChanged(qc: QueryClient, gone?: string, asked = false) {
  told = moment();
  const away = unwatched();
  const theirs = (query: Query) => Boolean(gone) && query.queryKey.includes(gone);
  const hearing = (query: Query) => {
    const d = query.state.data as Held | undefined;
    return !away && query.isActive() && d !== undefined && hears(d, asked);
  };
  const hear = qc.getQueryCache().findAll({ queryKey: ["messages"], predicate: (query) => !theirs(query) && hearing(query) });
  void qc.invalidateQueries({ queryKey: ["messages"], refetchType: away ? "none" : "active", predicate: (query) => !theirs(query) && !hear.includes(query) });
  for (const query of hear) void hearChange(qc, query.queryKey);
}

function ask(qc: QueryClient, key: readonly unknown[], k: string): Promise<void> {
  const going = asking.get(k);
  if (going) return going;
  let done: () => void = () => undefined;
  const now = new Promise<void>((settle) => { done = settle; });
  asking.set(k, now);
  void serve(qc, key, k).finally(done);
  return now;
}

// What moved of the held list at `key` once its view `held` heard the change, taken on the rows the page holds as it lands,
// with how many each tab holds now, a tab holding the copy open in the reader now where it stands. Where the view is gone,
// or what moved no longer lines up with what the page holds, the list is read again: opened afresh at the window it shows.
async function hear(qc: QueryClient, key: readonly unknown[], k: string, held: Held) {
  const opener = openers.get(k), began = moment();
  const said = await changesOf(held.view, opener && holdsOpen(opener.list) ? opener.kept : null);
  const now = qc.getQueryData<Held>(key);
  if (now?.view !== held.view) return;
  const next = said === GONE ? null : taken(now, said.batch, now.asked);
  if (said === GONE || !next) return void qc.invalidateQueries({ queryKey: key, exact: true });
  // When it was read matters only to what is shown ahead of it: with nothing shown, what moved nothing draws nothing.
  qc.setQueryData<Held>(key, { ...next, counts: said.counts ?? now.counts, read: showsAheadOf(now.read) ? began : now.read });
}

// The windows asked of the held list at `key`, and the changes it is to hear, one at a time, until the last asked is in. It
// is let go of in `asking` as that one is, with nothing between, so a window asked after waits for no one.
async function serve(qc: QueryClient, key: readonly unknown[], k: string) {
  try {
    for (;;) {
      const held = qc.getQueryData<Held>(key);
      if (!held) return void heard.delete(k);
      if (heard.delete(k)) {
        await hear(qc, key, k, held);
        continue;
      }
      const asked = wanted.get(k);
      if (!asked || (held.asked.first === asked.first && held.asked.count === asked.count)) return;
      const sent = await windowOf(held.view, asked);
      const now = qc.getQueryData<Held>(key);
      if (now?.view === held.view) {
        // Read again meanwhile, the list shows the view that brought, and an open of its own here is let go.
        const still = () => qc.getQueryData<Held>(key)?.view === now.view;
        const opener = openers.get(k);
        const next = (sent !== GONE && taken(now, sent, asked)) || (opener && { ...(await openHeld(opener.list, opener.kept, asked, still)), ...QUIET });
        if (!next) void qc.invalidateQueries({ queryKey: key, exact: true });
        else if (still()) qc.setQueryData<Held>(key, next);
      }
      if (wanted.get(k) === asked && !heard.has(k)) return;
    }
  } catch {
    // What the view holds is unknown, or the server is away: the window is asked again as the list next moves.
    qc.setQueryData<Held>(key, (held) => held && { ...held, asked: { first: -1, count: 0 } });
  } finally {
    asking.delete(k);
    moving.delete(k);
  }
}

// What a list shows, from its view, and what can be done with it.
export interface Listing {
  rows: Row[];                 // the rows the page holds, in the list's order, as a person's own commands leave them
  gone: ReadonlySet<string>;   // the copies on their way out of it, which its rows leave out
  held: Held | null;           // a held list's view: its window, its total and how many each tab holds
  syncing: boolean;
  syncFailed: boolean;
  catchingUp: boolean;
  error: string | undefined;
  isSuccess: boolean;
  isPending: boolean;
  isError: boolean;
  isFetching: boolean;
  refetch: () => void;
  show: (first: number, count: number) => void;   // the rows a held list shows now: its view sends what the page lacks
  rowAt: (at: number) => Promise<Row | undefined>;  // the row at place `at` of a held list, its window shown to have it
}

// A list, as the route says: `only` the Inbox tab it is held to, and `kept` the row open in the reader, which a tab, or a
// search, holds in its place whatever it is now.
export function useMessages(source: ListSource | null, grouped: boolean, only: MailTab | null = null, kept: RowName | null = null): Listing {
  const qc = useQueryClient();
  const scope = searchScope.useValue();
  const held = heldListOf(source, grouped, only, scope);
  const heldKey = ["messages", ...sourceKey(source), source?.kind === "search" ? scope : grouped, only ?? ""];
  // Left for another list (not refreshed in place, nor another of its tabs), a held list forgets where it was scrolled.
  const listNow = JSON.stringify(["messages", ...sourceKey(source)]);
  useEffect(() => () => forgetScrolled(qc, JSON.parse(listNow) as unknown[]), [qc, listNow]);
  // The copy open in the reader now, which the list's view holds where it stands as it hears a change: the reader moves
  // on without the list opening again.
  useEffect(() => {
    if (held) openers.set(JSON.stringify(heldKey), { list: held, kept });
  });
  const view = useQuery({
    queryKey: heldKey,
    enabled: held !== null,
    // Read again while an open is on its way, or left, the list cancels that open, whose view is let go as it answers: the
    // list shows only the open asked last. A search the index can't read is refused in words of its own, which the list
    // shows where its results would be.
    queryFn: async ({ signal }): Promise<Held> => {
      try {
        return await openHeld(held!, kept, wanted.get(JSON.stringify(heldKey)) ?? FIRST, () => !signal.aborted);
      } catch (e) {
        const no = held?.kind === "search" ? refusalOf(e) : null;
        if (!no || no.status !== 400) throw e;
        return { view: 0, dated: false, first: 0, asked: FIRST, read: 0, total: 0, rows: [], counts: null, leavesOut: { snoozed: false, muted: false }, ...QUIET, ...(no.detail ? { error: no.detail } : {}) };
      }
    },
    // The same list's other tab, until this one opens; never another list's rows.
    placeholderData: (was, before) => (before && JSON.stringify(before.queryKey.slice(0, -1)) === JSON.stringify(heldKey.slice(0, -1)) ? was : undefined),
  });
  const data = held !== null ? view.data ?? null : null;
  // Told of a change while it was being opened, or shown again from what was kept of it, with no opening on its way.
  const hearMissed = useEffectEvent(() => {
    if (!data || told <= data.read || unwatched() || qc.isFetching({ queryKey: heldKey, exact: true })) return;
    if (hears(data)) void hearChange(qc, heldKey);
    else void qc.invalidateQueries({ queryKey: heldKey, exact: true });
  });
  const opened = data?.view;
  useEffect(() => {
    if (opened) hearMissed();
  }, [opened]);
  const { rows, gone } = useShown(data);
  return {
    rows,
    gone,
    held: data,
    syncing: Boolean(data?.syncing),
    syncFailed: Boolean(data?.syncFailed),
    catchingUp: Boolean(data?.catchingUp),
    error: data?.error,
    isSuccess: view.isSuccess,
    isPending: view.isPending,
    isError: view.isError,
    isFetching: view.isFetching,
    refetch: () => void view.refetch(),
    show: (first, count) => void (held && showWindow(qc, heldKey, held, kept, { first, count })),
    rowAt: async (at) => {
      if (!held) return undefined;
      await showWindow(qc, heldKey, held, kept, { first: at, count: 1 }, true);
      return asShown(qc.getQueryData<Held>(heldKey) ?? null).rows.find((r) => r.at === at);
    },
  };
}

// Every account's folders, so the palette reaches them all.
export function useEveryAccountsFolders(accounts: string[]) {
  const answers = useQueries({ queries: accounts.map((a) => ({ queryKey: ["folders", a], queryFn: () => get(`/api/folders?account=${q(a)}`) })) });
  return new Map(accounts.map((a, i) => [a, answers[i]?.data?.folders ?? []]));
}

// A body as the reader opens it, by the copy it is. Only a `prefetch` answers `prefetched`, and the reader never asks for one.
export type Opened = Exclude<GetAnswers["/api/message/body"], { prefetched: boolean }>;

const warmed = new Set<string>();

// A body made ready on the server for when it opens, once a page. The server skips one it would have to wait for, and that
// one may be asked for again.
export function warmBody(copy: Copy): Promise<unknown> {
  const id = copyId(copy);
  if (warmed.has(id)) return Promise.resolve();
  warmed.add(id);
  return (get(`/api/message/body?${copyQuery(copy)}&prefetch=1`) as Promise<{ prefetched: boolean }>).then(
    (a) => { if (!a.prefetched) warmed.delete(id); },
    () => warmed.delete(id),
  );
}

const WARM_MEMBERS = 12;

// The members of a conversation a person might open next. The newest first, as a thread reads up from its end, and one at a
// time: the server skips a body it would have to wait for, so asked all at once it would warm one.
export async function warmMembers(members: Copy[], wanted: () => boolean) {
  for (const copy of members.slice(-WARM_MEMBERS).reverse()) {
    if (!wanted()) return;
    await warmBody(copy);
  }
}

// A body no reader shows any more is no longer asked for: filed as it loads, its copy is gone by the time the server answers,
// and the answer would only be a 404 nobody reads.
export const useBody = (copy: Copy | null) =>
  useQuery({
    queryKey: ["body", copy?.key, copy?.folder, copy?.uid],
    queryFn: ({ signal }) => get(`/api/message/body?${copyQuery(copy!)}`, { signal }) as Promise<Opened>,
    // Filed elsewhere while it is read, a message is another copy, whose body is the same: what is shown stays until it comes.
    placeholderData: (was, before) => (before?.queryKey[1] === copy?.key ? was : undefined),
    enabled: copy !== null,
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });

// A conversation, whole. `key` is a message of it: arriving mail can join it to another, whose id it goes on under, and by
// that message the server answers it still, under the id it has now.
export const useThread = (account: string, threadId: string, key: number) =>
  useQuery({
    queryKey: ["thread", account, threadId],
    queryFn: () => get(`/api/thread?account=${q(account)}&thread_id=${q(threadId)}&key=${key}`),
  });

export const useViews = () => useQuery({ queryKey: ["views"], queryFn: () => get("/api/views") });
