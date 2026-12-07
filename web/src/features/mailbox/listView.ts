// A folder's list and All inboxes, held as the core's views (#90). The server's view decides what the page holds: the rows it
// shows and a page on each side, sending only the rows the page lacks. The list asks for its rows a page at a time as it
// scrolls (data.ts), and each page is a window shown: the first opens the list again, as a list read again starts from its top,
// and the rest are windows of that view. A view the server has let go (it holds a few per person) is opened again at the window
// asked for.
//
// The server's view keeps the places the list had as it opened, and records what the page holds as it sends it. So a window
// is a window of the view only when the page's rows still line up with it: it asks from where the last window it was served
// ended, and the view's answer leaves it every row asked for. Otherwise (it took filed rows off its list, a window failed on its
// way and was asked again, or the list grew shorter since it opened) the list is opened again at that window, at its places
// now, as its route read them.
import { post, refusalOf } from "../../lib/api/client";
import type { PostAnswers, PostBodies } from "../../lib/api/types";

type Batch = NonNullable<PostAnswers["/api/view/visible"]["batch"]>;
export type ViewRow = Batch["ranges"][number]["rows"][number];
type Opened = PostAnswers["/api/view/open"];

// Which list: one account's folder, or every account's Inbox, as one row a conversation when grouped.
export type HeldList = { list: "folder"; account: string; folder: string; grouped: boolean } | { list: "inboxes"; grouped: boolean };

// What a window brings: its rows, the list's total, and how its folder's sync went where the list was opened for it.
export interface Shown { rows: ViewRow[]; total: number; syncing: boolean; syncFailed: boolean; catchingUp: boolean }

// One view, and the rows of it the page holds, by their place in the list.
class Held {
  readonly rows = new Map<number, ViewRow>();
  readonly id: number;
  total: number;
  // Where the last window the page was served of this view ended: the place a next window of it starts.
  next = 0;
  constructor(id: number, total: number) {
    this.id = id;
    this.total = total;
  }

  take(batch: Batch | null | undefined) {
    if (!batch) return;
    this.total = batch.total;
    const end = batch.held_first + batch.held_count;
    for (const at of this.rows.keys()) if (at < batch.held_first || at >= end) this.rows.delete(at);
    for (const range of batch.ranges) range.rows.forEach((row, i) => this.rows.set(range.first + i, row));
  }

  // The rows from `first`, as far as the page holds them in a run.
  run(first: number, count: number): ViewRow[] {
    const out: ViewRow[] = [];
    for (let at = first; at < Math.min(first + count, this.total); at++) {
      const row = this.rows.get(at);
      if (!row) break;
      out.push(row);
    }
    return out;
  }

  // The rows from `first` as a window shows them, the next window to start where they end.
  served(first: number, count: number): ViewRow[] {
    const rows = this.run(first, count);
    this.next = first + rows.length;
    return rows;
  }
}

// The views this page holds, by the list each is of, oldest first. Past `KEPT`, the oldest is let go.
const KEPT = 8;
const views = new Map<string, Held>();

const keyOf = (list: HeldList) => JSON.stringify(list);

function letGo(held: Held) {
  void post("/api/view/close", { view: held.id }).catch(() => undefined);
}

function keep(key: string, held: Held) {
  const was = views.get(key);
  views.delete(key);
  if (was && was.id !== held.id) letGo(was);
  views.set(key, held);
  for (const [oldest, view] of views) {
    if (views.size <= KEPT) break;
    views.delete(oldest);
    letGo(view);
  }
}

async function opened(key: string, list: HeldList, first: number, count: number): Promise<Shown> {
  const body: PostBodies["/api/view/open"] = { ...list, first, count };
  const a: Opened = await post("/api/view/open", body);
  const held = new Held(a.view, a.total);
  held.take(a.batch);
  keep(key, held);
  return { rows: held.served(first, count), total: held.total, syncing: Boolean(a.syncing), syncFailed: Boolean(a.sync_failed), catchingUp: Boolean(a.catching_up) };
}

const QUIET = { syncing: false, syncFailed: false, catchingUp: false };

// A later window opened afresh: it says nothing of the sync, which the first window said.
const again = async (key: string, list: HeldList, first: number, count: number): Promise<Shown> =>
  ({ ...(await opened(key, list, first, count)), ...QUIET });

// `count` rows of the list from `first`. The first window opens the list afresh; a later one is a window of the view open on it,
// while the page's rows line up with it.
export async function shown(list: HeldList, first: number, count: number): Promise<Shown> {
  const key = keyOf(list);
  const held = views.get(key);
  if (first === 0 || !held) return opened(key, list, first, count);
  if (first !== held.next) return again(key, list, first, count);
  try {
    held.take((await post("/api/view/visible", { view: held.id, first, count })).batch);
  } catch (e) {
    if (refusalOf(e)?.status !== 404) throw e;
    return again(key, list, first, count);
  }
  if (held.run(first, count).length < Math.min(first + count, held.total) - first) return again(key, list, first, count);
  return { rows: held.served(first, count), total: held.total, ...QUIET };
}
