// What a list's query holds: every list is held as the core's view (listView.ts), and the edits the page makes to one as it
// files and marks mail.
import type { Held } from "./listView";
import type { Row } from "./rows";

export type ListData = Held;
export const isHeld = (d: ListData | undefined): d is Held => Boolean(d && "view" in d);

// The rows a list's data holds, `edit`ed.
export function editList(data: ListData, edit: (rows: Row[]) => Row[]): ListData {
  return { ...data, rows: edit(data.rows) };
}

export type Sync = Pick<Held, "syncing" | "syncFailed" | "catchingUp">;

// A list's data with how its sync went changed by `to`.
export function syncedList(data: ListData, to: (was: Sync) => Sync): ListData {
  return { ...data, ...to(data) };
}
