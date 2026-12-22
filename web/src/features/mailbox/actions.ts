// What you can do to a message from anywhere: the list, the reader, the keyboard. Filing hides the row at once and
// asks the server; an answer of no, or no answer, puts it back and says so. Filing, marks and snooze are the core's
// commands (`/api/command/*`, mm_app's `Command`), each naming mail as the page holds it: a copy, or a conversation.
import type { QueryClient } from "@tanstack/react-query";
import { get, post, refusalOf } from "../../lib/api/client";
import { LIMITS } from "../../lib/api/limits.gen";
import type { FilingVerb, GetAnswers, PostAnswers, PostBodies, SnoozePreset } from "../../lib/api/types";
import { currentRoute, go, type Route } from "../../app/route";
import { createStore } from "../../lib/store";
import { copyId, copyOf, type Copy } from "../../lib/copy";
import type { Command, CommandName, Conversation } from "../../lib/core";
import { READ_ONLY_REFUSED, readOnlyOr, refusedReadOnly, undoWaits } from "../../lib/readOnly";
import { createFloat, OFFERS_MS, toast } from "../../lib/toast";
import { listsChanged } from "./data";
import { editList, type ListData } from "./listData";
import { filedWords, type Row } from "./rows";

export type Filing = FilingVerb;
const WORDS: Record<Filing, { verb: string; act: string }> = {
  archive: { verb: "Archived", act: "archive" },
  trash: { verb: "Trashed", act: "delete" },
  junk: { verb: "Marked junk", act: "mark junk" },
};

// A card on the brief or in Commitments has no list behind it to see the row leave, so it says where the mail went.
const FROM_A_CARD: Partial<Record<Filing, { said: string; undo: string }>> = {
  archive: { said: "Archived · in the mailbox's Archive", undo: "Archived" },
  trash: { said: "Deleted · in the mailbox's Trash", undo: "Deleted" },
};

// Rows on their way out, by copy (`copyId`). A refetch that lands meanwhile can't bring one back.
export const filing = createStore<ReadonlySet<string>>(new Set());
const hide = (ids: string[]) => filing.set(new Set([...filing.get(), ...ids]));
const unhide = (ids: string[]) => filing.set(new Set([...filing.get()].filter((id) => !ids.includes(id))));

// The rows x has marked, by copy. With any marked, the verb keys act on the whole set.
export const marked = createStore<ReadonlySet<string>>(new Set());
// Each marked row as it was when marked: a held list keeps only the rows near what it shows, and a row marked and scrolled
// far past is still among what the verbs act on.
const markedAs = new Map<string, Row>();
export function toggleMark(id: string, row?: Row) {
  const next = new Set(marked.get());
  if (next.delete(id)) markedAs.delete(id);
  else {
    next.add(id);
    if (row) markedAs.set(id, row);
  }
  marked.set(next);
}
export const markedRow = (id: string): Row | undefined => markedAs.get(id);
export const clearMarks = () => {
  markedAs.clear();
  marked.set(new Set());
};
// Copies that left the list are no longer marked: a verb on what is marked must not reach one that has gone.
function unmark(ids: Iterable<string>) {
  const next = new Set(marked.get());
  let changed = false;
  for (const id of ids) {
    markedAs.delete(id);
    changed = next.delete(id) || changed;
  }
  if (changed) marked.set(next);
}

export const undoFloat = createFloat(OFFERS_MS);
// A toast has just told a screen reader what happened: this adds what can be done about it.
export const offerUndo = (label: string) => undoFloat.show(label, "Undo is available");

// Whether MailMind runs read only, as the digest says: null until the digest has said.
export const readOnly = createStore<boolean | null>(null);
export const useReadOnly = () => readOnly.useValue();

// What a move to a folder is about: whose folders it may go to, and the one folder it is in, which it isn't offered.
export interface MoveAsk { account: string; from: string | null }
export const moveAsk = createStore<MoveAsk | null>(null);

// One id per bulk action, so one z reverses all of it. Unique across reloads: the undo stack outlives the page.
export const undoGroup = () => `ug-${crypto.randomUUID()}`;

function editRows(qc: QueryClient, edit: (rows: Row[]) => Row[]) {
  qc.setQueriesData<ListData>({ queryKey: ["messages"] }, (data) => data && editList(data, edit));
}

const patchRow = (qc: QueryClient, copy: Copy, change: Partial<Row>) =>
  editRows(qc, (rows) => rows.map((r) => (r.id === copyId(copy) ? { ...r, ...change } : r)));

let inFlight = 0;
// Some of what an action in flight took off the lists or marked on their rows didn't happen (a request failed, read only
// refused it, a conversation's members stayed): once it is done the lists are read afresh.
let unsure = false;

// What a change the page made may have moved: the lists (a held list's view hears it, and sends only what moved), the folders'
// counts and the digest. `afresh` where the page's own change to its rows went only in part: a held list's view hears only
// what the server moved, and would leave a row the page took off, or marked, as the page left it, so the lists open again.
export const readAgain = (qc: QueryClient, afresh = false) => {
  if (afresh) void qc.invalidateQueries({ queryKey: ["messages"] });
  else listsChanged(qc, undefined, true);
  void qc.invalidateQueries({ queryKey: ["folders"] });
  void qc.invalidateQueries({ queryKey: ["digest"] });
};

interface Answer { ok: true; msg?: string; filed?: Copy[]; count?: number; failed?: number; partial?: boolean; status?: string | null; queued?: unknown; undoable?: boolean | null }

// Take rows off the list, ask the server, and say how it went. A no or no answer puts them back, and read only's no says so in
// its own words. `rows` are copies, by `copyId`.
export async function act<R extends object>(qc: QueryClient, { rows, after, call, say, undoLabel, fail }: {
  rows: string[];
  after?: Route | null | undefined;
  call: () => Promise<R>;
  say: (r: R & Answer) => string;
  undoLabel?: (r: R & Answer) => string | null;
  fail: (reason: string) => string;
}) {
  hide(rows);
  const was = currentRoute();
  const there = after ? go(after, { replace: true }) : null;
  inFlight++;
  try {
    const r = (await call()) as R & Answer;
    if (r.failed || r.partial) unsure = true;     // the rows taken off below include some that stayed
    const gone = new Set([...rows, ...(r.filed ?? []).map(copyId)]);
    editRows(qc, (list) => list.filter((x) => !gone.has(x.id)));
    unmark(gone);
    qc.setQueryData<GetAnswers["/api/digest"]>(["digest"], (d) => d && { ...d, items: d.items.filter((x) => !gone.has(copyId(x))) });
    toast(say(r));
    const label = undoLabel?.(r);
    if (label) offerUndo(label);
  } catch (e) {
    toast(readOnlyOr(e, fail(e instanceof Error ? e.message : "")));
    if (there && location.pathname + location.search === there) go(was, { replace: true });   // it stayed, so back to it
  } finally {
    unhide(rows);
    if (--inFlight === 0) {
      readAgain(qc, unsure);
      unsure = false;
    }
  }
}

// A command of the core's contract, sent to its route, `/api/command/<command>`, its other fields the body: what the route
// answers. lib/core.test.ts holds each command's body to the body its route takes, which tsc can't follow through the
// command's name, so the body and the answer are said here as that route's.
export function command<C extends Command>({ command: name, ...body }: C) {
  type Path = `/api/command/${C["command"]}`;
  const path: `/api/command/${CommandName}` = `/api/command/${name}`;
  return post(path, body as PostBodies[typeof path]) as Promise<PostAnswers[Path]>;
}

// One message, or the conversation its row stands for, filed by a verb: the `file` command, of one row. Junk takes only the
// message, never its conversation.
export function fileRow(qc: QueryClient, kind: Filing, row: Copy, whole: boolean, after: Route | null, from?: "card") {
  const { verb, act: doing } = WORDS[kind];
  const card = from === "card" ? FROM_A_CARD[kind] : undefined;
  const n = (r: Answer) => r.count || 1;
  return act(qc, {
    rows: [copyId(row)],
    after,
    call: () => command({ command: "file", verb: kind, rows: [{ ...copyOf(row), whole: whole && kind !== "junk" }] }),
    say: (r) => {
      const said = filedWords(verb, r);
      return card && said === verb ? card.said : said;
    },
    undoLabel: (r) => (r.undoable ? (n(r) > 1 ? `${verb} ${n(r)}` : card?.undo ?? verb) : null),
    fail: () => `Couldn’t ${doing}`,
  });
}

// One message, or the conversation its row stands for, to a folder of its account's that a person picked.
export function moveRow(qc: QueryClient, to: string, label: string, row: Copy, whole: boolean, after: Route | null) {
  const n = (r: Answer) => r.count || 1;
  return act(qc, {
    rows: [copyId(row)],
    after,
    call: () => command({ command: "move", to, rows: [{ ...copyOf(row), whole }] }),
    say: (r) => filedWords("Moved", r, label),
    undoLabel: (r) => (r.undoable ? (n(r) > 1 ? `Moved ${n(r)}` : "Moved") : null),
    fail: (why) => `Couldn’t move${why ? `: ${why}` : ""}`,
  });
}

// What a verb is about: a copy, a whole thread, or the copies x marked. A copy may say its thread, for a verb on the thread.
// One message or one conversation, as a route that acts on the message takes it. Only a snooze also takes `copies`.
export type OneTarget = (Copy & { thread_id?: string | null }) | { account: string; thread_id: string };
export type Target = OneTarget | { copies: Copy[] };

export type Snoozing = { preset: SnoozePreset } | { until: string };

// What a snooze or an unsnooze is about, as its command names it: a whole conversation, or copies (one, or those marked).
const about = (target: Target) =>
  "copies" in target ? { copies: target.copies.map(copyOf) } : "key" in target ? { copies: [copyOf(target)] } : { account: target.account, thread_id: target.thread_id };

// The conversation a verb is about, as its command names it: by its account and thread, or by the copy open alone.
const conversation = (target: OneTarget): Conversation =>
  "key" in target ? copyOf(target) : { account: target.account, thread_id: target.thread_id };

// Marked copies go as many requests as the server's limit on one asks, under one undo group, as filing's do: one z brings
// them all back. A request that fails says how many stayed; when none went, it says why, as one request would.
export function snooze(qc: QueryClient, target: Target, when: Snoozing, rows: string[], after: Route | null) {
  const fail = (why: string) => `Couldn’t snooze${why ? `: ${why}` : ""}`;
  if (!("copies" in target)) {
    return act(qc, { rows, after, call: () => command({ command: "snooze", ...about(target), ...when }), say: () => "Snoozed", undoLabel: () => "Snoozed", fail });
  }
  const { copies } = target, group = undoGroup();
  let failed = 0;
  return act(qc, {
    rows,
    after,
    call: async () => {
      let first: unknown;
      for (let at = 0; at < copies.length; at += LIMITS.snooze_copies) {
        const chunk = copies.slice(at, at + LIMITS.snooze_copies);
        try {
          await command({ command: "snooze", ...about({ copies: chunk }), ...when, undo_group: group });
        } catch (e) {
          first ??= e;
          failed += chunk.length;
        }
      }
      if (first !== undefined && failed === copies.length) throw first;
      return { ok: true, failed };
    },
    say: () => (failed ? `Snoozed ${copies.length - failed}, ${failed} failed` : "Snoozed"),
    undoLabel: () => "Snoozed",
    fail,
  });
}

export function unsnooze(qc: QueryClient, target: Target, rows: string[], after: Route | null) {
  return act(qc, { rows, after, call: () => command({ command: "unsnooze", ...about(target) }), say: () => "Unsnoozed", fail: () => "Couldn’t unsnooze" });
}

export function mute(qc: QueryClient, target: OneTarget, rows: string[], after: Route | null) {
  return act(qc, {
    rows,
    after,
    call: () => command({ command: "mute", ...conversation(target) }),
    say: () => "Muted",
    undoLabel: () => "Muted",
    fail: (why) => `Couldn’t mute${why ? `: ${why}` : ""}`,
  });
}

export function unmute(qc: QueryClient, target: OneTarget, rows: string[], after: Route | null) {
  return act(qc, { rows, after, call: () => command({ command: "unmute", ...conversation(target) }), say: () => "Unmuted", fail: () => "Couldn’t unmute" });
}

export function dismissFollowup(qc: QueryClient, target: OneTarget, rows: string[], after: Route | null) {
  return act(qc, { rows, after, call: () => command({ command: "dismiss_follow_up", ...conversation(target) }), say: () => "Dismissed", fail: () => "Couldn’t dismiss" });
}

// Reply later pins the thread in a stack of its own, and doesn't take it off the Inbox as snooze does.
export function replyLater(qc: QueryClient, target: OneTarget, after: Route | null) {
  return act(qc, { rows: [], after, call: () => command({ command: "reply_later", ...conversation(target), on: true }), say: () => "Saved to Reply later", fail: (why) => `Couldn’t save${why ? `: ${why}` : ""}` });
}

export function replyLaterDone(qc: QueryClient, target: OneTarget, rows: string[], after: Route | null) {
  return act(qc, { rows, after, call: () => command({ command: "reply_later", ...conversation(target), on: false }), say: () => "Done", fail: () => "Couldn’t update" });
}

export type BulkVerb = Filing | "read" | "unread" | "star" | "mute";

// A verb on every marked row, under one undo group: filing as one request, the rest one request each.
export async function bulk(qc: QueryClient, verb: BulkVerb, rows: Row[], isWhole: (r: Row) => boolean, after: Route | null) {
  clearMarks();
  const ids = rows.map((r) => r.id);
  if (verb === "read" || verb === "unread" || verb === "star") {
    const change = verb === "star" ? { flagged: true } : { seen: verb === "read" };
    for (const r of rows) patchRow(qc, r, change);
    let failed = 0;
    for (const r of rows) {
      try {
        await command({ command: "flag", ...copyOf(r), ...(verb === "star" ? { flag: "flagged", on: true } : { flag: "seen", on: verb === "read" }) });
      } catch (e) {
        if (refusedReadOnly(e)) {   // read only refuses every one of them alike: none changed
          toast(READ_ONLY_REFUSED);
          readAgain(qc, true);            // the rows were marked as if it went
          return;
        }
        failed++;
      }
    }
    toast(failed ? `Updated ${rows.length - failed}, ${failed} failed` : `Updated ${rows.length}`);
    readAgain(qc, failed > 0);
    return;
  }
  const group = undoGroup();
  if (verb === "mute") {
    const threads = new Map(rows.filter((r) => r.threadId).map((r) => [`${r.account}\0${r.threadId}`, r]));
    let done = 0;
    await act(qc, {
      rows: ids,
      after,
      call: async () => {
        for (const r of threads.values()) {
          try {
            await command({ command: "mute", account: r.account, thread_id: r.threadId, undo_group: group });
            done++;
          } catch (e) {   // any other no is counted by what's left
            if (refusedReadOnly(e)) throw e;   // read only refuses every one alike: it says so, and the rows come back
          }
        }
        return { ok: true, failed: threads.size - done };
      },
      say: () => `Muted ${done} thread${done === 1 ? "" : "s"}`,
      undoLabel: () => (done ? `Muted ${done}` : null),
      fail: () => "Couldn’t mute",
    });
    return;
  }
  const said = (n: number) => `${WORDS[verb].verb} ${n}`;
  await inChunks(qc, rows, after, { said, undo: said, couldnt: `Couldn’t ${WORDS[verb].act}` }, (chunk) =>
    command({ command: "file", verb, rows: chunk.map((r) => ({ ...copyOf(r), whole: isWhole(r) })), undo_group: group }));
}

// Marked rows of one account to a folder of its own that a person picked.
export async function moveMarked(qc: QueryClient, to: string, label: string, rows: Row[], isWhole: (r: Row) => boolean, after: Route | null) {
  clearMarks();
  const group = undoGroup();
  await inChunks(qc, rows, after, { said: (n) => `Moved ${n} to ${label}`, undo: (n) => `Moved ${n}`, couldnt: "Couldn’t move" }, (chunk) =>
    command({ command: "move", to, rows: chunk.map((r) => ({ ...copyOf(r), whole: isWhole(r) })), undo_group: group }));
}

// As many requests as what one may file allows, each saying how its rows went. A request that fails counts all of its rows,
// unless read only refused it, which it does to all of them.
async function inChunks(qc: QueryClient, rows: Row[], after: Route | null, words: { said: (n: number) => string; undo: (n: number) => string; couldnt: string }, send: (chunk: Row[]) => Promise<PostAnswers["/api/command/file"]>) {
  const ids = rows.map((r) => r.id);
  let failed = 0, partial = false, undoable = false;
  await act(qc, {
    rows: ids,
    after,
    call: async () => {
      for (let at = 0; at < rows.length; at += LIMITS.bulk_rows) {
        const chunk = rows.slice(at, at + LIMITS.bulk_rows);
        try {
          const a = await send(chunk);
          failed += a.rows_failed;
          partial ||= a.partial;
          undoable ||= Boolean(a.undoable);
        } catch (e) {
          if (refusedReadOnly(e)) throw e;   // read only refuses every request alike: it says so, and the rows come back
          failed += chunk.length;
        }
      }
      return { ok: true, failed, partial };
    },
    say: () => (failed ? `${words.said(ids.length - failed)}, ${failed} failed` : partial ? `${words.said(ids.length)} — some messages stayed` : words.said(ids.length)),
    undoLabel: () => (undoable ? words.undo(ids.length - failed) : null),
    fail: () => words.couldnt,
  });
}

export async function undo(qc: QueryClient) {
  undoFloat.clear();
  let d: PostAnswers["/api/command/undo"];
  try {
    d = await command({ command: "undo" });
  } catch (e) {
    if (refusedReadOnly(e)) return toast(READ_ONLY_REFUSED);   // taking it back would reach a server: it stays on the stack
    const no = refusalOf(e);
    if (!no) return toast("Couldn’t undo");
    toast(no.problem["empty"] ? "Nothing to undo" : no.detail || "Couldn’t undo");
    readAgain(qc);
    return;
  }
  if (d.failed && d.waiting_for_full_run) toast(undoWaits(d.failed, d.waiting_for_full_run));
  else if (d.failed) toast(`${d.failed} couldn’t be restored — press z to try again`);
  else toast(`${d.label || "Action"} undone`);
  // A move's Undo gives each copy a new uid, so a conversation held from before names copies that are gone.
  qc.removeQueries({ queryKey: ["thread"] });
  readAgain(qc);
}

// A mark shown on the row at once and then asked of the server, for each of `copies`. A no puts the row back.
async function markRow(qc: QueryClient, row: Copy, shows: Partial<Row>, was: Partial<Row>, copies: () => Promise<Copy[]> | Copy[], send: (c: Copy) => Promise<unknown>, said: string, couldnt: string) {
  patchRow(qc, row, shows);
  try {
    for (const c of await copies()) await send(c);
    void qc.invalidateQueries({ queryKey: ["folders"] });
    toast(said);
  } catch (e) {
    patchRow(qc, row, was);
    toast(readOnlyOr(e, couldnt));
  }
}

export function setStar(qc: QueryClient, row: Copy & Pick<Row, "flagged">, copies: () => Promise<Copy[]> | Copy[] = () => [row]) {
  const on = !row.flagged;
  return markRow(qc, row, { flagged: on }, { flagged: !on }, copies, (c) => command({ command: "flag", ...copyOf(c), flag: "flagged", on }), on ? "Starred" : "Unstarred", "Couldn’t star");
}

// A conversation's row sums its members: it reads as read when none is unread, and as starred when any is. So marking it
// read or unstarring it takes every member that makes it so; the other way round, the copy the row names does.
const membersOf = async (row: Row) => (await get(`/api/thread?account=${encodeURIComponent(row.account)}&thread_id=${encodeURIComponent(row.threadId)}`)).items;

export function starRow(qc: QueryClient, row: Row, whole: boolean) {
  return setStar(qc, row, whole && row.flagged ? async () => (await membersOf(row)).filter((m) => m.flagged) : undefined);
}

// Opening a message marks it read after a moment on it, so running down a list with j leaves the rest unread.
const DWELL_MS = 1200;
let dwell: ReturnType<typeof setTimeout> | undefined;
export const cancelDwell = () => clearTimeout(dwell);

// A copy marked read or unread, shown on its row at once and then asked of the server: a no puts the row back. It answers why
// not, in words, or null once the server has it.
async function markSeen(qc: QueryClient, copy: Copy, seen: boolean): Promise<string | null> {
  patchRow(qc, copy, { seen });
  try {
    await command({ command: "flag", ...copyOf(copy), flag: "seen", on: seen });
    void qc.invalidateQueries({ queryKey: ["folders"] });
    return null;
  } catch (e) {
    patchRow(qc, copy, { seen: !seen });
    return readOnlyOr(e, "Couldn’t update");
  }
}

// What opening a message marks read, on its own. Read only would refuse it, so it isn't asked, and the row stays as the server
// has it rather than flicker; nor is it asked before the digest has said whether read only is on, as after a reload.
export function markOpenedRead(qc: QueryClient, copy: Copy) {
  if (readOnly.get() === false) void markSeen(qc, copy, true);
}

export function armDwell(qc: QueryClient, copy: Copy) {
  cancelDwell();
  dwell = setTimeout(() => markOpenedRead(qc, copy), DWELL_MS);
}

export async function markUnread(qc: QueryClient, copy: Copy) {
  cancelDwell();
  toast((await markSeen(qc, copy, false)) ?? "Marked unread");
}

// The row's own Mark read and Mark unread. On the open row the dwell mustn't then take it back.
export function seenRow(qc: QueryClient, row: Row, whole: boolean, open: boolean) {
  if (open) cancelDwell();
  const seen = !row.seen;
  return markRow(qc, row, { seen }, { seen: !seen }, whole && seen ? async () => (await membersOf(row)).filter((m) => !m.seen) : () => [row], (c) => command({ command: "flag", ...copyOf(c), flag: "seen", on: seen }), seen ? "Marked read" : "Marked unread", "Couldn’t update");
}
