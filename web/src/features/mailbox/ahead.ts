// What a person's commands do to rows, shown ahead of the lists that hold them: from the click a filed row is gone and a
// marked one marked, until its list has been read by a reading begun after the command was answered, which says how the
// row stands. A list's own data is only ever what its view sent, so a view has nothing of the page's to put right: what the
// server didn't take shows again once the list is read, a mail server's no after the answer included.
import { useMemo } from "react";
import type { QueryClient } from "@tanstack/react-query";
import { createStore } from "../../lib/store";
import type { Held } from "./listView";
import type { Row } from "./rows";

export type Marks = Partial<Pick<Row, "seen" | "flagged">>;

// What one command shows of the rows it is about, by copy (`copyId`): that they are gone, or how they are marked.
interface Ahead {
  ids: ReadonlySet<string>;
  marks: Marks | null;
  answered: number | null;     // when it was answered, by `moment`; null while it is in flight
}

const shown = createStore<readonly Ahead[]>([]);

// Commands as they are answered and lists as a reading of them begins, counted in the order they come.
let count = 0;
export const moment = () => ++count;

// Whether a command is shown ahead of a list read at `read`: one in flight, or answered since that reading began.
const isAheadOf = (read: number) => (a: Ahead) => a.answered === null || a.answered > read;
export const showsAheadOf = (read: number) => shown.get().some(isAheadOf(read));

// Show the rows `ids` gone, or marked, until the lists say how they stand: once the command is answered (`taken`, with every
// copy it took), or at once where it was refused.
export function showAhead(qc: QueryClient, ids: string[], marks: Marks | null = null) {
  let mine: Ahead = { ids: new Set(ids), marks, answered: null };
  // What every list the page keeps has been read since shows no more. A list being opened may have been read before it.
  const lists = qc.getQueryCache().findAll({ queryKey: ["messages"] }).flatMap((query) => (query.state.data as Held | undefined) ?? []);
  const oldest = qc.isFetching({ queryKey: ["messages"] }) ? 0 : Math.min(...lists.map((list) => list.read));
  shown.set([...shown.get().filter(isAheadOf(oldest)), mine]);
  const put = (now: Ahead[]) => shown.set(shown.get().flatMap((a) => (a === mine ? now : a)));
  return {
    taken(all: string[] = ids) {
      const answered = { ...mine, ids: new Set(all), answered: moment() };
      put([answered]);
      mine = answered;
    },
    refused: () => put([]),
  };
}

// The rows of `list` as the page shows them, and the copies gone from it, by what is shown ahead of it (`all`).
export function asShown(list: Held | null, all: readonly Ahead[] = shown.get()): { rows: Row[]; gone: ReadonlySet<string> } {
  const since = all.filter(isAheadOf(list?.read ?? 0));
  const gone = new Set(since.flatMap((a) => (a.marks ? [] : [...a.ids])));
  const rows = list?.rows ?? [];
  if (!since.length) return { rows, gone };
  const marked = (row: Row) => since.reduce((r, a) => (a.marks && a.ids.has(r.id) ? { ...r, ...a.marks } : r), row);
  return { rows: rows.filter((r) => !gone.has(r.id)).map(marked), gone };
}

export function useShown(list: Held | null) {
  const all = shown.useValue();
  return useMemo(() => asShown(list, all), [list, all]);     // by what it is made of: a row's own effects run as it changes
}

// The copies on their way out, which the brief and the panels leave out of what they last read until it is answered.
export function useGoing(): ReadonlySet<string> {
  const all = shown.useValue();
  return useMemo(() => new Set(all.flatMap((a) => (a.marks || a.answered !== null ? [] : [...a.ids]))), [all]);
}
