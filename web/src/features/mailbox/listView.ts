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
// Which list it is (`MailList`), a batch and its rows (`ViewBatch`, `MessageRow`) are the contract's, as every shell's list
// has them.
import { post, refusalOf } from "../../lib/api/client";
import type { LeftOut, MailList, RowName, RowRange, RowsShown, TabCounts, ViewAnswer, ViewBatch } from "../../lib/contract";
import { moment } from "./ahead";
import { fromView, type Row } from "./rows";

// Whether a list is in the order its mail came, newest first, which the list may mark by day (`inDaySections`): a search
// and the brief's lists are in an order of their own, so their rows say no day.
export const byDate = (list: MailList) => !["search", "needs_you", "safe_to_file", "topic"].includes(list.kind);

// What the page holds of a view: the rows from `first`, each with its place in the list (`Row.at`); the window it was last
// served for (`asked`); when the list was read, as `moment` counts it, which what is shown ahead of it goes by (ahead.ts);
// the list's total, how many each tab holds where it is one, what it leaves out of what is put aside, how its folder's sync
// went as it opened, and whether its rows say their day (`byDate`).
export interface Held {
  view: number;
  dated?: boolean;      // true where it says none
  first: number;
  asked: RowsShown;
  read: number;
  total: number;
  rows: Row[];
  counts: TabCounts | null;
  leavesOut: LeftOut;
  syncing: boolean;
  syncFailed: boolean;
  catchingUp: boolean;
  error?: string;       // a search the index can't read: the server's words, shown where its results would be
}
type Sync = Pick<Held, "syncing" | "syncFailed" | "catchingUp">;
export const QUIET: Sync = { syncing: false, syncFailed: false, catchingUp: false };

// Where the rows a list holds end: the place after the last.
export const endOf = (list: Held) => list.first + list.rows.length;

// The views this page holds, by the list each is of, oldest first. Past `KEPT`, the oldest is let go.
const KEPT = 8;
const views = new Map<string, number>();
// The windows on their way from each view, and the views let go meanwhile: a view is closed once nothing asked of it is
// still to come, so a window the list asked just before it opened again isn't refused for a view the page let go itself.
const onTheWay = new Map<number, number>();
const closing = new Set<number>();

export const keyOf = (list: MailList) => JSON.stringify(list);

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
export function taken(was: Held, batch: ViewBatch | null, asked: RowsShown): Held | null {
  if (!batch) return { ...was, asked };
  const { held_first: first, held_count: count } = batch;
  let kept = was.rows;
  if (batch.moved) {
    if (batch.moved.some((run) => run.from < was.first || run.from + run.count > endOf(was))) return null;
    kept = batch.moved.flatMap(({ from, to, count: n }) => was.rows.slice(from - was.first, from - was.first + n).map((row, i) => ({ ...row, at: to + i })));
  }
  const at = new Map([...kept, ...batch.ranges.flatMap(placed(was.dated ?? true))].map((row) => [row.at!, row]));
  const rows = Array.from({ length: count }, (_, i) => at.get(first + i)).filter((row) => row !== undefined);
  return rows.length < count ? null : { ...was, first, asked, total: batch.total, rows };
}

// The list opened afresh at the window `asked`: a new view, and the one this list had let go. `kept` is the row open in
// the reader, which a tab holds where it stands. `wanted` says, as the answer comes, whether the page still shows what
// it brings: a list read again twice at once shows only the open asked last, whichever answers first, so an open no
// longer wanted lets its own view go, and leaves the one the page shows open.
export async function openHeld(list: MailList, kept: RowName | null, asked: RowsShown, wanted: () => boolean = () => true): Promise<Held> {
  const read = moment();
  const a = await post("/api/view/open", { list, ...(tabOf(list) && kept ? { keep: kept } : {}), shown: asked });
  if (wanted()) keep(keyOf(list), a.view);
  else letGo(a.view);
  const empty: Held = {
    view: a.view, dated: byDate(list), first: 0, asked, read, total: a.batch.total, rows: [], counts: a.counts ?? null,
    leavesOut: a.leaves_out,
    syncing: a.sync === "syncing", syncFailed: a.sync === "failed", catchingUp: a.sync === "catching_up",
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

// The batch `view` sends for the window `shown`: null where the page lacks none of what it is to hold.
export async function windowOf(view: number, shown: RowsShown): Promise<ViewBatch | null | typeof GONE> {
  const a = await orGone(view, () => post("/api/view/show", { view, shown }));
  return a === GONE ? GONE : a.batch;
}

const tabOf = (list: MailList) => ("only" in list ? list.only : undefined);

// Whether a list holds the row open in the reader where it stands as it hears a change, though it no longer fits: the
// Inbox's tabs, and a search, whose `is:unread` would else let go of each message as it is read.
export const holdsOpen = (list: MailList) => Boolean(tabOf(list)) || list.kind === "search";

// What moved of the rows the page holds once `view` heard its list change (no batch where nothing did), and how many rows
// each tab holds now where it is one. `kept` is the row open in the reader now, which a tab holds where it stands.
export async function changesOf(view: number, kept: RowName | null = null): Promise<ViewAnswer | typeof GONE> {
  return orGone(view, () => post("/api/view/hear", { view, ...(kept ? { keep: kept } : {}) }));
}
