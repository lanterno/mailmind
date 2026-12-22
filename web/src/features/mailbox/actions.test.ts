import type { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get, post } from "../../lib/api/client";
import { LIMITS } from "../../lib/api/limits.gen";
import { copyOf, type Copy } from "../../lib/copy";
import { toast } from "../../lib/toast";
import { armDwell, bulk, clearMarks, dismissFollowup, fileRow, filing, marked, markedRow, markOpenedRead, moveMarked, moveRow, mute, readOnly, replyLater, replyLaterDone, seenRow, snooze, starRow, toggleMark, undo, unmute, unsnooze } from "./actions";
import type { Row } from "./rows";

vi.mock("../../lib/api/client", () => ({ get: vi.fn(), post: vi.fn(), refusalOf: vi.fn() }));
vi.mock("../../lib/toast", () => ({ toast: vi.fn(), OFFERS_MS: 8000, createFloat: () => ({ show: vi.fn(), clear: vi.fn() }) }));

const aPageLoad = async () => {
  vi.resetModules();
  return (await import("./actions")).undoGroup;
};

it("gives each undo group an id of its own across page loads, since the undo stack outlives a page", async () => {
  const first = await aPageLoad(), second = await aPageLoad();
  const ids = [first(), first(), second(), second()];
  expect(new Set(ids).size).toBe(4);
  for (const id of ids) expect(id).toMatch(/^ug-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
});

describe("snoozing marked rows", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const marked = (n: number): Copy[] => Array.from({ length: n }, (_, i) => ({ key: i + 1, folder: "INBOX", uid: 1000 + i }));
  const sent = () => vi.mocked(post).mock.calls.map(([path, body]) => ({ path, ...(body as { copies: Copy[]; preset: string; undo_group: string }) }));
  const snoozing = (copies: Copy[]) => snooze(qc, { copies }, { preset: "tomorrow" }, copies.map((c) => `${c.key}:${c.uid}:${c.folder}`), null);

  beforeEach(() => {
    vi.mocked(post).mockReset().mockResolvedValue({ ok: true, count: 1, until: 1 });
    vi.mocked(toast).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("sends 1,200 as three requests of at most the server's limit, under one undo group", async () => {
    const copies = marked(1200);
    await snoozing(copies);
    const asks = sent();
    expect(LIMITS.snooze_copies).toBe(500);
    expect(asks.map((a) => [a.path, a.copies.length, a.preset])).toEqual([
      ["/api/command/snooze", 500, "tomorrow"], ["/api/command/snooze", 500, "tomorrow"], ["/api/command/snooze", 200, "tomorrow"]]);
    expect(asks.flatMap((a) => a.copies)).toEqual(copies);
    expect(new Set(asks.map((a) => a.undo_group)).size).toBe(1);
    expect(asks[0]!.undo_group).toMatch(/^ug-/);
    expect(toast).toHaveBeenCalledWith("Snoozed");
  });

  it("sends as many as one request may name as one request", async () => {
    await snoozing(marked(LIMITS.snooze_copies));
    expect(sent().map((a) => a.copies.length)).toEqual([LIMITS.snooze_copies]);
  });

  it("says how many failed when a request fails, and still sends the rest", async () => {
    vi.mocked(post).mockResolvedValueOnce({ ok: true, count: 500, until: 1 }).mockRejectedValueOnce(new Error("HTTP 502"));
    await snoozing(marked(1200));
    expect(sent()).toHaveLength(3);
    expect(toast).toHaveBeenCalledWith("Snoozed 700, 500 failed");
  });

  it("says why when none went, as one request would", async () => {
    vi.mocked(post).mockRejectedValue(new Error("bad snooze time"));
    await snoozing(marked(1200));
    expect(sent()).toHaveLength(3);
    expect(toast).toHaveBeenCalledWith("Couldn’t snooze: bad snooze time");
  });
});

describe("the core's commands, as each verb sends one", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const one: Copy = { key: 7, folder: "INBOX", uid: 70 };
  const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `${i + 1}:${1000 + i}:INBOX`, key: i + 1, folder: "INBOX", uid: 1000 + i, account: "ada@example.test", threadId: null, seen: false, flagged: false })) as unknown as Row[];

  beforeEach(() => {
    vi.mocked(post).mockReset().mockResolvedValue({ ok: true, count: 1, failed: 0, queued: 0, undoable: true, rows_failed: 0, partial: false, filed: [] });
    vi.mocked(toast).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("files one message, or the conversation its row stands for, as a file command of one row", async () => {
    await fileRow(qc, "archive", one, false, null);
    await fileRow(qc, "trash", one, true, null);
    expect(vi.mocked(post).mock.calls).toEqual([
      ["/api/command/file", { verb: "archive", rows: [{ ...one, whole: false }] }],
      ["/api/command/file", { verb: "trash", rows: [{ ...one, whole: true }] }]]);
    expect(toast).toHaveBeenCalledWith("Archived");
  });

  it("junks only the message, even from a conversation's row", async () => {
    await fileRow(qc, "junk", one, true, null);
    expect(vi.mocked(post).mock.calls).toEqual([["/api/command/file", { verb: "junk", rows: [{ ...one, whole: false }] }]]);
  });

  it("files marked rows as one file command, and marks each as a flag command", async () => {
    await bulk(qc, "trash", rows(2), (r) => r.key === 2, null);
    const [[path, body]] = vi.mocked(post).mock.calls as [[string, { verb: string; rows: unknown[]; undo_group: string }]];
    expect([path, body.verb, body.rows]).toEqual(["/api/command/file", "trash", [{ ...copyOf(rows(2)[0]!), whole: false }, { ...copyOf(rows(2)[1]!), whole: true }]]);
    expect(body.undo_group).toMatch(/^ug-/);
    vi.mocked(post).mockClear();
    await bulk(qc, "read", rows(1), () => false, null);
    await bulk(qc, "star", rows(1), () => false, null);
    expect(vi.mocked(post).mock.calls).toEqual([
      ["/api/command/flag", { ...copyOf(rows(1)[0]!), flag: "seen", on: true }],
      ["/api/command/flag", { ...copyOf(rows(1)[0]!), flag: "flagged", on: true }]]);
  });

  it("snoozes a message as its copy, and a conversation by its account and thread", async () => {
    await snooze(qc, one, { preset: "tomorrow" }, ["7:70:INBOX"], null);
    await snooze(qc, { account: "ada@example.test", thread_id: "t1" }, { until: "2026-11-03T08:00:00" }, ["7:70:INBOX"], null);
    await unsnooze(qc, one, ["7:70:INBOX"], null);
    expect(vi.mocked(post).mock.calls).toEqual([
      ["/api/command/snooze", { copies: [one], preset: "tomorrow" }],
      ["/api/command/snooze", { account: "ada@example.test", thread_id: "t1", until: "2026-11-03T08:00:00" }],
      ["/api/command/unsnooze", { copies: [one] }]]);
  });

  it("names the conversation a verb is about by its account and thread, or by the copy open alone", async () => {
    const whole = { account: "ada@example.test", thread_id: "t1" }, alone = { ...one, thread_id: "t1" };
    await mute(qc, whole, ["7:70:INBOX"], null);
    await unmute(qc, alone, ["7:70:INBOX"], null);
    await replyLater(qc, alone, null);
    await replyLaterDone(qc, whole, ["7:70:INBOX"], null);
    await dismissFollowup(qc, whole, ["7:70:INBOX"], null);
    expect(vi.mocked(post).mock.calls).toEqual([
      ["/api/command/mute", whole],
      ["/api/command/unmute", one],
      ["/api/command/reply_later", { ...one, on: true }],
      ["/api/command/reply_later", { ...whole, on: false }],
      ["/api/command/dismiss_follow_up", whole]]);
  });

  it("mutes each marked conversation once, under one undo group, and undoes the last thing done with no group", async () => {
    const [a, b] = rows(2);
    await bulk(qc, "mute", [{ ...a!, account: "ada@example.test", threadId: "t1" }, { ...b!, account: "ada@example.test", threadId: "t1" }], () => true, null);
    const [[path, body]] = vi.mocked(post).mock.calls as [[string, { undo_group: string }]];
    expect(vi.mocked(post)).toHaveBeenCalledTimes(1);
    expect([path, body]).toEqual(["/api/command/mute", { account: "ada@example.test", thread_id: "t1", undo_group: body.undo_group }]);
    expect(body.undo_group).toMatch(/^ug-/);
    vi.mocked(post).mockClear();
    await undo({ ...qc, removeQueries: vi.fn() } as unknown as QueryClient);
    expect(vi.mocked(post).mock.calls).toEqual([["/api/command/undo", {}]]);
  });
});

describe("moving to a folder someone picked", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const marked = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `${i + 1}:${1000 + i}:INBOX`, key: i + 1, folder: "INBOX", uid: 1000 + i, threadId: null })) as unknown as Row[];
  const sent = () => vi.mocked(post).mock.calls.map(([path, body]) => ({ path, ...(body as { to: string; rows: unknown[]; undo_group: string }) }));

  beforeEach(() => {
    vi.mocked(post).mockReset().mockResolvedValue({ ok: true, count: 1, undoable: true, rows_failed: 0, partial: false });
    vi.mocked(toast).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  const one: Copy = { key: 7, folder: "INBOX", uid: 70 };

  it("sends one message with the folder as a move of one row, and says where it went", async () => {
    await moveRow(qc, "Clients/Acme", "Acme", one, false, null);
    expect(vi.mocked(post).mock.calls).toEqual([["/api/command/move", { to: "Clients/Acme", rows: [{ ...one, whole: false }] }]]);
    expect(toast).toHaveBeenCalledWith("Moved to Acme");
  });

  it("sends a conversation as its row, which stands for all of it", async () => {
    await moveRow(qc, "Clients", "Clients", one, true, null);
    expect(vi.mocked(post).mock.calls).toEqual([["/api/command/move", { to: "Clients", rows: [{ ...one, whole: true }] }]]);
  });

  it("says why when the server won't", async () => {
    vi.mocked(post).mockRejectedValueOnce(new Error("no such folder on this account"));
    await moveRow(qc, "Gone", "Gone", one, false, null);
    expect(toast).toHaveBeenCalledWith("Couldn’t move: no such folder on this account");
  });

  it("sends more marked rows than one request may name as more requests, under one undo group", async () => {
    const rows = marked(LIMITS.bulk_rows + 3);
    await moveMarked(qc, "Clients", "Clients", rows, () => false, null);
    const asks = sent();
    expect(asks.map((a) => [a.path, a.to, a.rows.length])).toEqual([["/api/command/move", "Clients", LIMITS.bulk_rows], ["/api/command/move", "Clients", 3]]);
    expect(new Set(asks.map((a) => a.undo_group)).size).toBe(1);
    expect(toast).toHaveBeenCalledWith(`Moved ${rows.length} to Clients`);
  });

  it("names each row's conversation only where the row stands for one", async () => {
    const rows = marked(2);
    await moveMarked(qc, "Clients", "Clients", rows, (r) => r === rows[1], null);
    expect(sent()[0]!.rows).toEqual([{ ...copyOf(rows[0]!), whole: false }, { ...copyOf(rows[1]!), whole: true }]);
  });

  it("counts every row of a request that failed, and still sends the rest", async () => {
    vi.mocked(post).mockRejectedValueOnce(new Error("HTTP 502"));
    await moveMarked(qc, "Clients", "Clients", marked(LIMITS.bulk_rows + 3), () => false, null);
    expect(sent()).toHaveLength(2);
    expect(toast).toHaveBeenCalledWith("Moved 3 to Clients, " + LIMITS.bulk_rows + " failed");
  });
});

describe("a conversation row's star and read buttons", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const member = (key: number, seen: boolean, flagged: boolean) => ({ key, folder: "INBOX", uid: 100 + key, seen, flagged });
  const row = (over: Partial<Row>): Row => ({ id: "1:101:INBOX", key: 1, folder: "INBOX", uid: 101, account: "ada@example.test", threadId: "t1", seen: false, flagged: false, count: 3, ...over }) as Row;
  const asked = () => vi.mocked(post).mock.calls.map(([path, body]) => [path, (body as Copy).key, (body as { flag: string }).flag, (body as { on: boolean }).on]);

  beforeEach(() => {
    vi.mocked(post).mockReset().mockResolvedValue({ ok: true });
    vi.mocked(get).mockReset().mockResolvedValue({ ok: true, items: [member(1, false, false), member(2, true, true), member(3, false, true)] } as never);
    vi.mocked(toast).mockReset();
    vi.mocked(qc.setQueriesData).mockReset();
  });

  it("marks read every member that is unread, as the row reads read only when none is", async () => {
    await seenRow(qc, row({ seen: false }), true, false);
    expect(asked()).toEqual([["/api/command/flag", 1, "seen", true], ["/api/command/flag", 3, "seen", true]]);
    expect(toast).toHaveBeenCalledWith("Marked read");
  });

  it("marks unread only the copy the row names, which is enough for it to read unread", async () => {
    await seenRow(qc, row({ seen: true }), true, false);
    expect(get).not.toHaveBeenCalled();
    expect(asked()).toEqual([["/api/command/flag", 1, "seen", false]]);
  });

  it("unstars every member that is starred, as the row reads starred while any is", async () => {
    await starRow(qc, row({ flagged: true }), true);
    expect(asked()).toEqual([["/api/command/flag", 2, "flagged", false], ["/api/command/flag", 3, "flagged", false]]);
    expect(toast).toHaveBeenCalledWith("Unstarred");
  });

  it("stars only the copy the row names", async () => {
    await starRow(qc, row({ flagged: false }), true);
    expect(get).not.toHaveBeenCalled();
    expect(asked()).toEqual([["/api/command/flag", 1, "flagged", true]]);
  });

  it("asks the server for no members of a row that is one message", async () => {
    await seenRow(qc, row({ seen: false }), false, false);
    expect(get).not.toHaveBeenCalled();
    expect(asked()).toEqual([["/api/command/flag", 1, "seen", true]]);
  });

  it("puts the row back and says so when the server says no", async () => {
    vi.mocked(post).mockRejectedValue(new Error("HTTP 500"));
    await seenRow(qc, row({ seen: false }), true, false);
    expect(vi.mocked(qc.setQueriesData)).toHaveBeenCalledTimes(2);
    expect(toast).toHaveBeenCalledWith("Couldn’t update");
  });
});

describe("a marked row filed on its own", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const filed = { id: "7:70:INBOX", key: 7, folder: "INBOX", uid: 70 } as unknown as Row;
  const other = { id: "8:80:INBOX", key: 8, folder: "INBOX", uid: 80 } as unknown as Row;

  beforeEach(() => {
    clearMarks();
    vi.mocked(post).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("is no longer marked once it has gone, and the rest stay marked", async () => {
    vi.mocked(post).mockResolvedValue({ ok: true, undoable: true });
    toggleMark(filed.id, filed);
    toggleMark(other.id, other);
    await fileRow(qc, "archive", filed, false, null);
    expect([...marked.get()]).toEqual([other.id]);
    expect(markedRow(filed.id)).toBeUndefined();
    expect(markedRow(other.id)).toBe(other);
  });
  it("stays marked when it didn't go", async () => {
    vi.mocked(post).mockRejectedValue(new Error("HTTP 502"));
    toggleMark(filed.id, filed);
    await fileRow(qc, "archive", filed, false, null);
    expect([...marked.get()]).toEqual([filed.id]);
    expect(markedRow(filed.id)).toBe(filed);
  });
});

describe("the lists once an action went only in part", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `${i + 1}:${1000 + i}:INBOX`, key: i + 1, folder: "INBOX", uid: 1000 + i, account: "ada@example.test", threadId: `t${i + 1}`, seen: false, flagged: false })) as unknown as Row[];
  const refused = () => Object.assign(new Error("MailMind is running read-only"), { status: 409, readOnly: true });
  // The lists opened again, whole, rather than each held list's view hearing what the server moved.
  const afresh = () => vi.mocked(qc.invalidateQueries).mock.calls.filter(([filters]) => JSON.stringify(filters) === JSON.stringify({ queryKey: ["messages"] }));
  const filed = { ok: true as const, count: 1, undoable: true, rows_failed: 0, partial: false };

  beforeEach(() => {
    vi.mocked(post).mockReset().mockResolvedValue(filed);
    vi.mocked(qc.invalidateQueries).mockReset();
    vi.mocked(toast).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("are heard from their views where every row went", async () => {
    await moveMarked(qc, "Clients", "Clients", rows(3), () => false, null);
    await bulk(qc, "read", rows(3), () => false, null);
    expect(afresh()).toEqual([]);
  });

  it("open again where a request of marked rows failed, so the rows it left come back", async () => {
    vi.mocked(post).mockRejectedValueOnce(new Error("HTTP 502"));
    await moveMarked(qc, "Clients", "Clients", rows(LIMITS.bulk_rows + 3), () => false, null);
    expect(afresh()).toHaveLength(1);
  });

  it("open again where the server says some of a filing's messages stayed", async () => {
    vi.mocked(post).mockResolvedValueOnce({ ...filed, partial: true }).mockResolvedValueOnce({ ok: true, count: 1, failed: 2 });
    await bulk(qc, "archive", rows(2), () => true, null);
    await fileRow(qc, "archive", rows(1)[0]!, true, null);
    expect(afresh()).toHaveLength(2);
  });

  it("open again where read only refused marked rows marked read, or one of them failed, so they show as they are", async () => {
    vi.mocked(post).mockRejectedValueOnce(refused());
    await bulk(qc, "read", rows(3), () => false, null);
    expect(afresh()).toHaveLength(1);
    vi.mocked(post).mockResolvedValueOnce({ ok: true }).mockRejectedValueOnce(new Error("HTTP 502"));
    await bulk(qc, "star", rows(2), () => false, null);
    expect(afresh()).toHaveLength(2);
  });

  it("open again where a conversation of those marked wasn't muted, and are heard again once one goes whole", async () => {
    vi.mocked(post).mockResolvedValueOnce({ ok: true }).mockRejectedValueOnce(new Error("HTTP 502"));
    await bulk(qc, "mute", rows(2), () => true, null);
    expect(afresh()).toHaveLength(1);
    await bulk(qc, "mute", rows(2), () => true, null);
    expect(afresh()).toHaveLength(1);
  });
});

describe("a change read only refuses", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), removeQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const WORDS = "Read only is on, so nothing was changed.";
  // The server's 409, as the client throws it: what the page reads is `readOnly`.
  const refused = () => Object.assign(new Error("MailMind is running read-only"), { status: 409, readOnly: true });
  const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `${i + 1}:${1000 + i}:INBOX`, key: i + 1, folder: "INBOX", uid: 1000 + i, account: "ada@example.test", threadId: `t${i + 1}`, seen: false, flagged: false })) as unknown as Row[];
  const one: Copy = { key: 7, folder: "INBOX", uid: 70 };

  beforeEach(() => {
    vi.mocked(post).mockReset().mockRejectedValue(refused());
    vi.mocked(get).mockReset();
    vi.mocked(toast).mockReset();
    vi.mocked(qc.setQueriesData).mockReset();
    vi.stubGlobal("location", { pathname: "/", search: "" });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("says so in its own words when filing is refused, and the row comes back", async () => {
    await fileRow(qc, "archive", one, false, null);
    expect(toast).toHaveBeenCalledWith(WORDS);
    expect(filing.get().size).toBe(0);
  });

  it("says so for a move, not the server's words", async () => {
    await moveRow(qc, "Clients", "Clients", one, false, null);
    expect(toast).toHaveBeenCalledWith(WORDS);
    expect(toast).not.toHaveBeenCalledWith(expect.stringContaining("Couldn’t move"));
  });

  it("asks once for marked rows, since it refuses every request alike, and says so rather than counting them failed", async () => {
    await moveMarked(qc, "Clients", "Clients", rows(LIMITS.bulk_rows + 3), () => false, null);
    expect(vi.mocked(post).mock.calls).toHaveLength(1);
    expect(toast).toHaveBeenCalledWith(WORDS);
    await bulk(qc, "archive", rows(3), () => false, null);
    expect(toast).toHaveBeenLastCalledWith(WORDS);
  });

  it("stops at the first star or read mark of marked rows, and says so", async () => {
    await bulk(qc, "star", rows(3), () => false, null);
    expect(vi.mocked(post).mock.calls).toHaveLength(1);
    expect(toast).toHaveBeenCalledWith(WORDS);
    expect(toast).not.toHaveBeenCalledWith(expect.stringMatching(/^Updated/));
  });

  it("says so for muting marked conversations", async () => {
    await bulk(qc, "mute", rows(2), () => true, null);
    expect(vi.mocked(post).mock.calls).toHaveLength(1);
    expect(toast).toHaveBeenCalledWith(WORDS);
  });

  it("puts a row's mark back and says so", async () => {
    await seenRow(qc, { ...rows(1)[0]!, seen: false }, false, false);
    expect(vi.mocked(qc.setQueriesData)).toHaveBeenCalledTimes(2);
    expect(toast).toHaveBeenCalledWith(WORDS);
    await starRow(qc, rows(1)[0]!, false);
    expect(toast).toHaveBeenLastCalledWith(WORDS);
  });

  it("says so for a snooze", async () => {
    await snooze(qc, { key: 7, folder: "INBOX", uid: 70 }, { preset: "tomorrow" }, ["7:70:INBOX"], null);
    expect(toast).toHaveBeenCalledWith(WORDS);
  });

  it("says so for an Undo that would reach a server, which stays to undo", async () => {
    await undo(qc);
    expect(toast).toHaveBeenCalledWith(WORDS);
    expect(qc.removeQueries).not.toHaveBeenCalled();
  });

  it("says of a group only partly undone that what read only kept waits for it to be off, not to press z again", async () => {
    const undone = { ok: true as const, label: "Archived", account: null, folder: null, remaining: 1, reversed: 1 };
    vi.mocked(post).mockResolvedValueOnce({ ...undone, failed: 2, waiting_for_full_run: 2 });
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("2 couldn’t be restored while read only is on — undo again once it’s off");
    vi.mocked(post).mockResolvedValueOnce({ ...undone, failed: 3, waiting_for_full_run: 1 });
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("3 couldn’t be restored — 1 of them wait until read only is off");
    vi.mocked(post).mockResolvedValueOnce({ ...undone, failed: 2, waiting_for_full_run: 0 });
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("2 couldn’t be restored — press z to try again");
  });
});

describe("opening a message", () => {
  const qc = { setQueriesData: vi.fn(), setQueryData: vi.fn(), invalidateQueries: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
  const one: Copy = { key: 7, folder: "INBOX", uid: 70 };

  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(post).mockReset().mockResolvedValue({ ok: true });
    vi.mocked(qc.setQueriesData).mockReset();
    readOnly.set(false);
  });
  afterEach(() => {
    readOnly.set(false);
    vi.useRealTimers();
  });

  it("marks it read after a moment on it", async () => {
    armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(1200);
    expect(vi.mocked(post).mock.calls).toEqual([["/api/command/flag", { ...one, flag: "seen", on: true }]]);
  });

  it("asks no server to mark it read while read only is on, which would refuse it, and leaves its row as it was", async () => {
    readOnly.set(true);
    armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(5000);
    markOpenedRead(qc, one);              // a conversation's member, opened
    expect(post).not.toHaveBeenCalled();
    expect(qc.setQueriesData).not.toHaveBeenCalled();
  });

  it("asks no server to mark it read before the digest has said whether read only is on, as after a reload", async () => {
    vi.resetModules();                    // a page as it loads: nothing has said yet
    const loaded = await import("./actions");
    const { post: posted } = await import("../../lib/api/client");
    vi.mocked(posted).mockResolvedValue({ ok: true });
    loaded.armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(5000);
    loaded.markOpenedRead(qc, one);
    expect(posted).not.toHaveBeenCalled();
    expect(qc.setQueriesData).not.toHaveBeenCalled();
    loaded.readOnly.set(false);           // the digest says read only is off
    loaded.markOpenedRead(qc, one);
    expect(vi.mocked(posted).mock.calls).toEqual([["/api/command/flag", { ...one, flag: "seen", on: true }]]);
  });
});
