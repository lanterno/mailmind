// The page's lists held as the core's views (#90): a folder's and All inboxes, the views that aren't folders (Snoozed, Muted,
// Waiting, Reply later), a search and the brief's lists. The server's view decides what the page holds: the rows it
// shows and a page on each side, sending only the rows the page lacks, and the page keeps those and nothing else, so a list
// of 90,000 holds as few rows at its end as at its top. The list says which of its rows it shows as it scrolls (MessageList),
// and each window it shows is a window of its view (data.ts asks them one at a time).
//
// The server's view keeps the places the list had as it opened, and records what the page holds as it sends it. When the
// event stream says the list may have changed, the page asks the view to hear it (`changesOf`), and the view sends only what
// moved: the rows the page holds that the list still holds as they were, to their new places, and the rows it lacks now.
// So the page's rows line up with the view only while it has kept every batch the view sent: a window that fails on its
// way, a batch that leaves the page lacking a row it is to hold, and a view the server has let go (it holds a few per
// person) all open the list again at that window, at its places now. An Inbox tab is a view of its own (`only`), which
// holds the copy open in the reader where it stands (`keep`), as a search does (`holdsOpen`).
//
// A batch and its rows are the contract's (`ViewBatch`, `MessageRow`, from lib/core.ts), as every shell's list takes them.
import { post, refusalOf } from "../../lib/api/client";
import type { PostAnswers, PostBodies, SearchScope, ViewBrief, ViewTab, ViewTabCounts } from "../../lib/api/types";
import { copyOf, type Copy } from "../../lib/copy";
import type { RowRange, ViewBatch } from "../../lib/core";
import { fromView, type Row } from "./rows";

type Batch = ViewBatch;
type Opened = PostAnswers["/api/view/open"];

// Which list: one account's folder, or every account's Inbox, as one row a conversation when grouped, and the Inbox tab it
// is held to, if any; a view that isn't a folder, of one account or (with none) every account; what a search finds, as
// `/api/search` reads it; or one of the brief's lists, a topic by its label.
export type HeldList = (
  | { list: "folder"; account: string; folder: string }
  | { list: "inboxes" }
  | { list: "snoozed" | "muted" | "waiting" | "replylater"; account?: string }
  | { list: "search"; q: string; scope: SearchScope; account: string; thread?: string; lane?: string }
  | { list: "brief"; brief: ViewBrief; label?: string }
) & { grouped: boolean; only?: ViewTab };

// Whether a list is in the order its mail came, newest first, which the list may mark by day (`inDaySections`): a search
// and the brief's lists are in an order of their own, so their rows say no day.
export const byDate = (list: HeldList) => list.list !== "search" && list.list !== "brief";

// A window of a list: the rows it shows, `count` of them from `first`.
export interface Shown { first: number; count: number }

// What the page holds of a view: the rows from `first`, `count` of them, each with its place in the list (`Row.at`), but
// any the page took off it since (filed); the window it was last served for (`asked`); the list's total, how many each tab
// holds where it is one, how its folder's sync went as it opened, and whether its rows say their day (`byDate`).
export interface Held {
  view: number;
  dated?: boolean;      // true where it says none
  first: number;
  count: number;
  asked: Shown;
  total: number;
  rows: Row[];
  counts: ViewTabCounts | null;
  syncing: boolean;
  syncFailed: boolean;
  catchingUp: boolean;
  error?: string;       // a search the index can't read: the server's words, shown where its results would be
}

// The views this page holds, by the list each is of, oldest first. Past `KEPT`, the oldest is let go.
const KEPT = 8;
const views = new Map<string, number>();
// The windows on their way from each view, and the views let go meanwhile: a view is closed once nothing asked of it is
// still to come, so a window the list asked just before it opened again isn't refused for a view the page let go itself.
const onTheWay = new Map<number, number>();
const closing = new Set<number>();

export const keyOf = (list: HeldList) => JSON.stringify(list);

// The copy open in the reader, and the conversation it is read in where it is open as one: a tab holds that one's row,
// whichever of its messages the row shows.
export interface Kept extends Copy { account?: string; thread?: string }
const keepOf = (kept: Kept) => ({ ...copyOf(kept), ...(kept.thread ? { account: kept.account, thread: kept.thread } : {}) });

function letGo(view: number) {
  if (onTheWay.has(view)) closing.add(view);
  else void post("/api/view/close", { view }).catch(() => undefined);
}

function keep(key: string, view: number) {
  const was = views.get(key);
  views.delete(key);
  if (was !== undefined && was !== view) letGo(was);
  views.set(key, view);
  for (const [oldest, id] of views) {
    if (views.size <= KEPT) break;
    views.delete(oldest);
    letGo(id);
  }
}

const placed = (dated: boolean) => (range: RowRange) =>
  range.rows.map((it, i) => ({ ...fromView(it, range.first + i), ...(dated ? {} : { ts: null }) }));

// `was` with the batch its view sent for the window `asked` taken: what it held outside the batch's held range dropped, and
// the rows it sent added. A batch from a change its view heard (`moved`) carries the rows the page holds that the list
// still holds as they were to their new places, and lets go of the rest. Null when the page would lack a row of that range,
// held neither before nor sent now, or a change moves rows the page never held: the view and the page no longer line up.
// A row the page took off itself (filed) stays off, wherever the view moves its place.
export function taken(was: Held, batch: Batch | null | undefined, asked: Shown): Held | null {
  if (!batch) return { ...was, asked };
  const first = batch.held_first, end = first + batch.held_count;
  const sent = batch.ranges.flatMap(placed(was.dated ?? true));
  const has = new Set(sent.map((r) => r.at));
  let kept: Row[];
  if (batch.moved) {
    const at = new Map(was.rows.map((r) => [r.at!, r]));
    kept = [];
    for (const run of batch.moved) {
      if (run.from < was.first || run.from + run.count > was.first + was.count) return null;
      for (let i = 0; i < run.count; i++) {
        has.add(run.to + i);
        const row = at.get(run.from + i);
        if (row) kept.push({ ...row, at: run.to + i });
      }
    }
    for (let place = first; place < end; place++) if (!has.has(place)) return null;
  } else {
    for (let place = first; place < end; place++) if ((place < was.first || place >= was.first + was.count) && !has.has(place)) return null;
    kept = was.rows;
  }
  const rows = [...kept.filter((r) => r.at! >= first && r.at! < end), ...sent].sort((a, b) => a.at! - b.at!);
  return { ...was, first, count: end - first, asked, total: batch.total, rows };
}

// The list opened afresh at the window `asked`: a new view, and the one this list had let go. `kept` is the copy open in
// the reader, which a tab holds where it stands. `wanted` says, as the answer comes, whether the page still shows what
// it brings: a list read again twice at once shows only the open asked last, whichever answers first, so an open no
// longer wanted lets its own view go, and leaves the one the page shows open.
export async function openHeld(list: HeldList, kept: Kept | null, asked: Shown, wanted: () => boolean = () => true): Promise<Held> {
  const body: PostBodies["/api/view/open"] = { ...list, ...(list.only && kept ? { keep: keepOf(kept) } : {}), ...asked };
  const a: Opened = await post("/api/view/open", body);
  if (wanted()) keep(keyOf(list), a.view);
  else letGo(a.view);
  const empty: Held = {
    view: a.view, dated: byDate(list), first: 0, count: 0, asked, total: a.total, rows: [], counts: a.counts ?? null,
    syncing: Boolean(a.syncing), syncFailed: Boolean(a.sync_failed), catchingUp: Boolean(a.catching_up),
  };
  return taken(empty, a.batch, asked) ?? empty;
}

// What a window's answer says when the view no longer answers for what the page holds: let go, the list changed under it,
// or the answer never came. The list is opened again there.
export const GONE = "gone";

// A request to `view` answered, or GONE where the view no longer answers for what the page holds. It counts as on its way
// until it is in, so the view isn't closed under it.
async function orGone<T>(view: number, asking: () => Promise<T>): Promise<T | typeof GONE> {
  onTheWay.set(view, (onTheWay.get(view) ?? 0) + 1);
  try {
    return await asking();
  } catch (e) {
    const no = refusalOf(e);
    if (no && no.status !== 404) throw e;
    return GONE;
  } finally {
    const left = onTheWay.get(view)! - 1;
    if (left > 0) onTheWay.set(view, left);
    else {
      onTheWay.delete(view);
      if (closing.delete(view)) letGo(view);
    }
  }
}

// The batch `view` sends for the window from `first`, `count` rows: null where the page lacks none of what it is to hold.
export async function windowOf(view: number, first: number, count: number): Promise<Batch | null | typeof GONE> {
  const a = await orGone(view, () => post("/api/view/visible", { view, first, count }));
  return a === GONE ? GONE : a.batch ?? null;
}

// Whether a list holds the copy open in the reader where it stands as it hears a change, though it no longer fits: the
// Inbox's tabs, and a search, whose `is:unread` would else let go of each message as it is read.
export const holdsOpen = (list: HeldList) => Boolean(list.only) || list.list === "search";

// What moved of the rows the page holds once `view` heard its list change (null where nothing did), and how many rows each
// tab holds now where it is one. `kept` is the copy open in the reader now, which a tab holds where it stands.
export async function changesOf(view: number, kept: Kept | null = null): Promise<{ batch: Batch | null; counts: ViewTabCounts | null } | typeof GONE> {
  const a = await orGone(view, () => post("/api/view/changed", { view, ...(kept ? { keep: keepOf(kept) } : {}) }));
  return a === GONE ? GONE : { batch: a.batch ?? null, counts: a.counts ?? null };
}
