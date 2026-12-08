// What a list's query holds: a held list's view (listView.ts), or a list read a page at a time through its route, and the
// edits the page makes to either as it files and marks mail.
import type { InfiniteData } from "@tanstack/react-query";
import type { Held } from "./listView";
import type { Row } from "./rows";

export interface ListPage { rows: Row[]; hasMore: boolean; total: number; syncing: boolean; syncFailed: boolean; catchingUp: boolean; error?: string }

export type ListData = InfiniteData<ListPage, number> | Held;
export const isHeld = (d: ListData | undefined): d is Held => Boolean(d && "view" in d);

// The rows a list's data holds, `edit`ed: a held list's, or each page's.
export function editList(data: ListData, edit: (rows: Row[]) => Row[]): ListData {
  if (isHeld(data)) return { ...data, rows: edit(data.rows) };
  return { ...data, pages: data.pages.map((page) => ({ ...page, rows: edit(page.rows) })) };
}

export type Sync = Pick<ListPage, "syncing" | "syncFailed" | "catchingUp">;

// A list's data with how its sync went changed by `to`.
export function syncedList(data: ListData, to: (was: Sync) => Sync): ListData {
  if (isHeld(data)) return { ...data, ...to(data) };
  return { ...data, pages: data.pages.map((p) => ({ ...p, ...to(p) })) };
}
