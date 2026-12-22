// What the tray says of each row, apart from the screen. Read only queues nothing a person asks for, so a row that waits while it
// is on is one a full run queued earlier, and waits for the next; a draft saved read-only is kept on this Mac instead.
import { ApiError } from "../../lib/api/client";
import type { GetAnswers } from "../../lib/api/types";

export type Held = GetAnswers["/api/pending"]["items"][number];
export type Waiting = GetAnswers["/api/outbox"]["drafts"][number];

// A folder_gone change was given back because another app deleted or renamed its folder, which no retry undoes.
const WHY: Record<string, string> = {
  refused: "the server refused it",
  no_folder: "no folder to move it to",
  folder_gone: "its folder was deleted or renamed in another app",
  "account removed": "its account is gone",
};

// Why a change is still waiting: stuck, and why; or when it goes.
export function heldWhy(p: Pick<Held, "state" | "error" | "attempts">, readOnly: boolean): string {
  if (p.state === "error") return WHY[p.error ?? ""] ?? "couldn’t reach the server";
  return readOnly ? "waits for a full run" : p.attempts ? `tried ${p.attempts}×, trying again` : "once the server is back";
}

// What is said of a change's Retry or Discard the core refused: it is being tried now, or it settled before the tray was read
// again; else it still waits, and the core may say why it couldn't.
export function refusedWords(what: "retry" | "discard", e: unknown): string {
  const no = e instanceof ApiError ? e : null;
  if (no?.busy) return "It’s being tried now. Try again in a moment";
  if (no?.status === 404) return "It has already settled";
  return no?.detail ? `Couldn’t ${what} it: ${no.detail}` : `Couldn’t ${what} it`;
}

// What a change couldn't do, said when one is given back (the event stream's `given_back`).
const COULDNT: Record<string, string> = {
  archive: "archive", trash: "delete", junk: "mark junk", move: "move", flag: "change a flag",
};

// The words for a change given back: a move or a mark is answered as soon as it is accepted, so a server that refuses
// it later says so here, and its message is listed as it was again. Why is the tray's.
export function givenBackWords(given: { op?: string; why?: string }): string {
  const what = COULDNT[given.op ?? ""] ?? "make a change";
  return `Couldn’t ${what} — ${WHY[given.why ?? ""] ?? "couldn’t reach the server"}`;
}

// Why a draft is in the tray: kept on this Mac by a read-only save, which it leaves only when saved again with read only off;
// or on its way to or off its server.
export function draftWhy(d: Pick<Waiting, "kept" | "discarding" | "attempts">, readOnly: boolean): string {
  if (d.kept) return "Kept on this Mac";
  const goes = d.discarding ? "leaves the server" : "reaches the server";
  return readOnly ? `${goes} on a full run` : d.attempts ? `tried ${d.attempts}×, trying again` : `${goes} once it’s back`;
}
