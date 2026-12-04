import { createStore } from "../../lib/store";

export const curateOpen = createStore(false);

// The filter the dialog holds: one being made, or with an id one being edited.
export interface FilterForm { id?: string; q: string; star: boolean; read: boolean }
export const filterForm = createStore<FilterForm | null>(null);
export const newFilter = (q = ""): FilterForm => ({ q, star: true, read: false });      // a filter has to do something

// The shelf life the dialog holds: one being given, or with `hours` one a sender or a domain has, being changed.
export interface ShelfForm { token: string; hours: number | null }
export const shelfForm = createStore<ShelfForm | null>(null);
