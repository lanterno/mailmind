// What the mailbox reads, and when it reads it again. The event stream says what changed (app/realtime.ts); a query
// refetches in place, so the row you are on and what you were reading stay put.
import { useEffect } from "react";
import { useInfiniteQuery, useQuery, useQueryClient, type Query, type QueryClient, useQueries } from "@tanstack/react-query";
import { get, refusalOf } from "../../lib/api/client";
import type { AnyOf, GetAnswers, SearchScope, ViewTab } from "../../lib/api/types";
import { sourceKey, type ListSource } from "../../app/route";
import { pref } from "../../lib/prefs";
import { copyId, copyQuery, eachCopyOnce, type Copy } from "../../lib/copy";
import { fromDigest, needsYou, safeToFile, topicItems, type DigestItem } from "./digest";
import { isHeld, type ListData, type ListPage, type Sync } from "./listData";
import { GONE, changesOf, openHeld, taken, windowOf, type Held, type HeldList, type Shown } from "./listView";
import { fromFolder, fromSearch, type Row } from "./rows";

const PAGE = 200;
const q = encodeURIComponent;

export type { ListData, ListPage } from "./listData";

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

// A virtual folder (Snoozed, Muted, Waiting, Reply later) is read whole by the server, a page at a time: `account` is "" for
// one over every account, and each row names its own.
async function virtualPage(account: string, folder: string, grouped: boolean, offset: number): Promise<ListPage> {
  const group = grouped ? "&group=thread" : "";
  const whose = account ? `account=${q(account)}&` : "";
  const d: AnyOf<GetAnswers["/api/messages"]> = await get(`/api/messages?${whose}folder=${q(folder)}&limit=${PAGE}&offset=${offset}${group}`);
  return {
    rows: d.items.map((it) => fromFolder(it)),
    hasMore: d.has_more,
    total: d.total,
    syncing: Boolean(d.syncing),
    syncFailed: Boolean(d.sync_failed),
    catchingUp: Boolean(d.catching_up),
  };
}

const isVirtual = (folder: string) => folder.startsWith("__");


// Search all your accounts or the one you're on, kept across reloads. With no account in mind, all of them.
export type { SearchScope };
export const searchScope = pref("search_scope");
export const setSearchScope = (s: SearchScope) => searchScope.set(s);

// A query the index can't read is refused in words of its own, which the list shows where its results would be. A lane's
// list leaves out the Trash and Junk, as the server reads `lane`.
async function searchPage(query: string, account: string, offset: number, scope: SearchScope, thread: string | undefined, lane: string | undefined): Promise<ListPage> {
  let d: AnyOf<GetAnswers["/api/search"]>;
  try {
    const where = thread ? `scope=account&account=${q(account)}&thread=${q(thread)}` : `scope=${account ? scope : "all"}&account=${q(account)}`;
    d = await get(`/api/search?q=${q(query)}&${where}${lane ? `&lane=${q(lane)}` : ""}&limit=${PAGE}&offset=${offset}`);
  } catch (e) {
    const no = refusalOf(e);
    if (!no) throw e;
    return { rows: [], hasMore: false, total: 0, syncing: false, syncFailed: false, catchingUp: false, ...(no.detail ? { error: no.detail } : {}) };
  }
  return { rows: (d.items ?? []).map(fromSearch), hasMore: Boolean(d.has_more), total: d.total ?? 0, syncing: false, syncFailed: false, catchingUp: false };
}

// What the digest answers, as a list. Nothing here asks the AI: a topic comes from the brief as it is stored.
async function digestPage(source: Extract<ListSource, { kind: "digest" }>): Promise<ListPage> {
  const { items } = await get("/api/digest");
  let chosen: DigestItem[];
  if (source.list === "topic") {
    const groups = (await get("/api/briefing")).groups ?? [];
    chosen = topicItems(groups.find((g) => g.label === source.label)?.messages ?? [], items);
  } else chosen = source.list === "needs" ? needsYou(items) : safeToFile(items);
  const rows = chosen.map(fromDigest);
  return { rows, hasMore: false, total: rows.length, syncing: false, syncFailed: false, catchingUp: false };
}

// A real folder, or every account's Inbox (newest first, from what is stored: an account that's away leaves the rest in
// place, and the sync pill and the account alert speak for it), is held as the core's view, held to an Inbox tab where it
// is one. Anything else is read a page at a time through its route.
export function heldListOf(source: ListSource | null, grouped: boolean, only: ViewTab | null): HeldList | null {
  const tab = only ? { only } : {};
  if (source?.kind === "folder" && source.account && !isVirtual(source.folder)) return { list: "folder", account: source.account, folder: source.folder, grouped, ...tab };
  if (source?.kind === "allInboxes") return { list: "inboxes", grouped, ...tab };
  return null;
}

// What a held list shows first, before it has said what it shows: its top.
const FIRST: Shown = { first: 0, count: 50 };
// The window each held list last asked for, by its query's key: where it opens again when what it holds changed.
const wanted = new Map<string, Shown>();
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
    const d = query.state.data as ListData | undefined;
    return isHeld(d) && d.first > 0;
  } });
}

const QUIET: Sync = { syncing: false, syncFailed: false, catchingUp: false };

// The held lists whose view is to hear that its list may have changed, by their query's key, and the list and the copy open
// in the reader each is shown with now, which a tab's view holds where it stands as it hears a change, and which it opens
// again with where its view is gone.
const heard = new Set<string>();
const openers = new Map<string, { list: HeldList; kept: Copy | null }>();

// Show the window `want` of the held list at `key`: the batch its view sends taken on the rows the page holds as it lands
// (so rows filed meanwhile stay off), or the list opened again there. A window asked while another is on its way waits for
// it, and only the last asked meanwhile goes; each ask is done once that one is in. A list not open yet opens at the last one
// asked. One a move asks for (`move`) isn't taken over by what the list says it shows while it is on its way.
function showWindow(qc: QueryClient, key: readonly unknown[], list: HeldList, kept: Copy | null, want: Shown, move = false): Promise<void> {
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

// What the lists show may have changed (the event stream said so, or the page changed mail itself): a held list on screen
// hears it from its view, which sends only what moved, and the rest are read again, as are held lists still reading their
// folder (opened again, they say how that went) and any list while nobody is looking at the tab, which is read once the tab
// is back. `gone`: an account removed, whose own lists the server no longer answers for, so they aren't read again.
export function listsChanged(qc: QueryClient, gone?: string) {
  const away = typeof document !== "undefined" && document.hidden;
  const theirs = (query: Query) => Boolean(gone) && query.queryKey.includes(gone);
  const hearing = (query: Query) => {
    const d = query.state.data as ListData | undefined;
    return !away && query.isActive() && isHeld(d) && !d.syncing && !d.catchingUp;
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
  const opener = openers.get(k);
  const said = await changesOf(held.view, opener?.list.only ? opener.kept : null);
  const now = qc.getQueryData<ListData>(key);
  if (!isHeld(now) || now.view !== held.view) return;
  const next = said === GONE ? null : taken(now, said.batch, now.asked);
  if (said === GONE || !next) return void qc.invalidateQueries({ queryKey: key, exact: true });
  const counted: Held = { ...next, counts: said.counts ?? now.counts };
  qc.setQueryData<ListData>(key, counted);
}

// The windows asked of the held list at `key`, and the changes it is to hear, one at a time, until the last asked is in. It
// is let go of in `asking` as that one is, with nothing between, so a window asked after waits for no one.
async function serve(qc: QueryClient, key: readonly unknown[], k: string) {
  try {
    for (;;) {
      const held = qc.getQueryData<ListData>(key);
      if (!isHeld(held)) return void heard.delete(k);
      if (heard.delete(k)) {
        await hear(qc, key, k, held);
        continue;
      }
      const asked = wanted.get(k);
      if (!asked || (held.asked.first === asked.first && held.asked.count === asked.count)) return;
      const sent = await windowOf(held.view, asked.first, asked.count);
      const now = qc.getQueryData<ListData>(key);
      if (isHeld(now) && now.view === held.view) {
        // Read again meanwhile, the list shows the view that brought, and an open of its own here is let go.
        const still = () => {
          const there = qc.getQueryData<ListData>(key);
          return isHeld(there) && there.view === now.view;
        };
        const opener = openers.get(k);
        const next = (sent !== GONE && taken(now, sent, asked)) || (opener && { ...(await openHeld(opener.list, opener.kept, asked, still)), ...QUIET });
        if (!next) void qc.invalidateQueries({ queryKey: key, exact: true });
        else if (still()) qc.setQueryData<ListData>(key, next);
      }
      if (wanted.get(k) === asked && !heard.has(k)) return;
    }
  } catch {
    // What the view holds is unknown, or the server is away: the window is asked again as the list next moves.
    const held = qc.getQueryData<ListData>(key);
    if (isHeld(held)) {
      const unsure: Held = { ...held, asked: { first: -1, count: 0 } };
      qc.setQueryData<ListData>(key, unsure);
    }
  } finally {
    asking.delete(k);
    moving.delete(k);
  }
}

// What a list shows, from its view or its pages, and what can be done with it.
export interface Listing {
  rows: Row[];                 // the rows the page holds, in the list's order, each copy once
  held: Held | null;           // a held list's view: its window, its total and how many each tab holds
  syncing: boolean;
  syncFailed: boolean;
  catchingUp: boolean;
  error: string | undefined;
  isSuccess: boolean;
  isPending: boolean;
  isError: boolean;
  isFetching: boolean;
  hasMore: boolean;            // a list read a page at a time has another
  loadingMore: boolean;
  loadMore: () => void;
  refetch: () => void;
  show: (first: number, count: number) => void;   // the rows a held list shows now: its view sends what the page lacks
  rowAt: (at: number) => Promise<Row | undefined>;  // the row at place `at` of a held list, its window shown to have it
}

// A list, as the route says: `only` the Inbox tab it is held to, and `kept` the copy open in the reader, which a tab holds in
// its place whatever it is now.
export function useMessages(source: ListSource | null, grouped: boolean, only: ViewTab | null = null, kept: Copy | null = null): Listing {
  const qc = useQueryClient();
  const scope = searchScope.useValue();
  const held = heldListOf(source, grouped, only);
  const enabled = Boolean(source) && source?.kind !== "documents" && !(source?.kind === "folder" && source.folder === "__screener__");
  const heldKey = ["messages", ...sourceKey(source), grouped, only ?? ""];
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
    enabled: enabled && held !== null,
    // Read again while an open is on its way, or left, the list cancels that open, whose view is let go as it answers: the
    // list shows only the open asked last.
    queryFn: ({ signal }): Promise<ListData> => openHeld(held!, kept, wanted.get(JSON.stringify(heldKey)) ?? FIRST, () => !signal.aborted),
    // The same list's other tab, until this one opens; never another list's rows.
    placeholderData: (was, before) => (before && JSON.stringify(before.queryKey.slice(0, -1)) === JSON.stringify(heldKey.slice(0, -1)) ? was : undefined),
  });
  const paged = useInfiniteQuery({
    queryKey: ["messages", ...sourceKey(source), source?.kind === "search" ? scope : grouped],
    enabled: enabled && held === null,
    initialPageParam: 0,
    queryFn: ({ pageParam }) => {
      if (source?.kind === "folder") return virtualPage(source.account, source.folder, grouped, pageParam);
      if (source?.kind === "across") return virtualPage("", source.folder, grouped, pageParam);
      if (source?.kind === "search") return searchPage(source.q, source.account, pageParam, scope, source.thread, source.lane);
      return digestPage(source as Extract<ListSource, { kind: "digest" }>);
    },
    getNextPageParam: (last, pages) => (last.hasMore ? pages.reduce((n, p) => n + p.rows.length, 0) : undefined),
  });
  if (held !== null) {
    const data = isHeld(view.data) ? view.data : null;
    return {
      rows: data?.rows ?? [],
      held: data,
      syncing: Boolean(data?.syncing),
      syncFailed: Boolean(data?.syncFailed),
      catchingUp: Boolean(data?.catchingUp),
      error: undefined,
      isSuccess: view.isSuccess,
      isPending: view.isPending,
      isError: view.isError,
      isFetching: view.isFetching,
      hasMore: false,
      loadingMore: false,
      loadMore: () => undefined,
      refetch: () => void view.refetch(),
      show: (first, count) => void showWindow(qc, heldKey, held, kept, { first, count }),
      rowAt: async (at) => {
        await showWindow(qc, heldKey, held, kept, { first: at, count: 1 }, true);
        const d = qc.getQueryData<ListData>(heldKey);
        return isHeld(d) ? d.rows.find((r) => r.at === at) : undefined;
      },
    };
  }
  const pages = paged.data?.pages ?? [];
  const last = pages.at(-1);
  return {
    rows: eachCopyOnce(pages.flatMap((p) => p.rows)),
    held: null,
    syncing: Boolean(last?.syncing),
    syncFailed: Boolean(last?.syncFailed),
    catchingUp: Boolean(last?.catchingUp),
    error: last?.error,
    isSuccess: paged.isSuccess,
    isPending: paged.isPending,
    isError: paged.isError,
    isFetching: paged.isFetching,
    hasMore: Boolean(paged.hasNextPage),
    loadingMore: paged.isFetchingNextPage,
    loadMore: () => void paged.fetchNextPage(),
    refetch: () => void paged.refetch(),
    show: () => undefined,
    rowAt: async () => undefined,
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
    enabled: copy !== null,
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });

export const useThread = (account: string | undefined, threadId: string | undefined) =>
  useQuery({
    queryKey: ["thread", account, threadId],
    queryFn: () => get(`/api/thread?account=${q(account!)}&thread_id=${q(threadId!)}`),
    enabled: Boolean(account && threadId),
  });

export const useViews = () => useQuery({ queryKey: ["views"], queryFn: () => get("/api/views") });
