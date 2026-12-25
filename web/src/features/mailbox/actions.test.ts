import { act } from "react";
import type { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, post } from "../../lib/api/client";
import type { Command, CommandDone, RowName } from "../../lib/contract";
import { alone, conversationOf, type Copy } from "../../lib/copy";
import { OFFERS_MS, toast, toastUnderWay } from "../../lib/toast";
import {
  armDwell, bulk, clearMarks, dismissFollowup, fileRow, givenBack, marked, markOpenedRead, moveMarked,
  moveRow, mute, readOnly, replyLater, replyLaterDone, setSeen, snooze, star, toggleMark, undo, undoGone, unmute,
  unsnooze,
} from "./actions";
import { cleanup, renderHook } from "../../lib/testing/renderHook";
import { asShown, moment, useGoing } from "./ahead";
import type { Held } from "./listView";
import { offerUndo, takeOffer, undoFloat } from "./offers";
import type { Row } from "./rows";

vi.mock("../../lib/api/client", async (real) => ({ ...(await real<typeof import("../../lib/api/client")>()), post: vi.fn() }));
vi.mock("../../lib/toast", async (real) => ({ ...(await real<typeof import("../../lib/toast")>()), toast: vi.fn(), toastUnderWay: vi.fn() }));

const A = "ada@example.test";
const qc = { setQueryData: vi.fn(), invalidateQueries: vi.fn(), removeQueries: vi.fn(), isFetching: vi.fn(), getQueryCache: () => ({ findAll: () => [] }) } as unknown as QueryClient;
const one: Copy = { key: 7, folder: "INBOX", uid: 70 };
const conversation = conversationOf(one, A, "t1");
const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `${i + 1}:${1000 + i}:INBOX`, key: i + 1, folder: "INBOX", uid: 1000 + i, account: A, threadId: `t${i + 1}`, seen: false, flagged: false })) as unknown as Row[];
const conversationsOf = (r: Row): RowName => conversationOf(r, r.account, r.threadId);
// The row of `one`, and what the page shows of a list of `rows` read as this is called, whatever is asked of them after.
const itself = { id: "7:70:INBOX", ...one, account: A, seen: false, flagged: false } as unknown as Row;
function listed(...rows: Row[]) {
  const read = moment();
  return () => asShown({ rows, read } as Held).rows;
}

// What a command came to: all of what it was about, one message unless `over` says more.
const done = (over: Partial<CommandDone> = {}): CommandDone => ({ count: 1, failed: 0, rows_failed: 0, partial: false, filed: [], undo_group: "command:1", waiting_for_full_run: 0, ...over });
// The commands sent, each to the one route that takes them.
const asked = () => vi.mocked(post).mock.calls.map(([path, body]) => {
  expect(path).toBe("/api/command");
  return body as Command;
});
// The next command sent stays in flight until what this gives is called with its answer, or its refusal.
function inFlight() {
  let answer: (v: CommandDone) => void = () => undefined, no: (e: Error) => void = () => undefined;
  vi.mocked(post).mockImplementationOnce(() => new Promise((settle, fail) => { [answer, no] = [settle, fail]; }));
  return (v: CommandDone | Error = done()) => (v instanceof Error ? no(v) : answer(v));
}
// What was read again.
const reads = () => vi.mocked(qc.invalidateQueries).mock.calls.map(([filters]) => filters!.queryKey![0]);

beforeEach(() => {
  vi.mocked(post).mockReset().mockResolvedValue(done());
  vi.mocked(toast).mockReset();
  vi.mocked(toastUnderWay).mockReset();
  for (const called of [qc.setQueryData, qc.invalidateQueries, qc.removeQueries]) vi.mocked(called).mockReset();
  vi.mocked(qc.isFetching).mockReset().mockReturnValue(0);
  takeOffer();
  clearMarks();
  readOnly.set(false);
  vi.stubGlobal("location", { pathname: "/", search: "" });
});
afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

describe("the command each verb sends", () => {
  it("names the row it is about: a message by its copy, a conversation with the copy at hand", async () => {
    await fileRow(qc, "archive", alone(one), null);
    await fileRow(qc, "trash", conversation, null);
    await moveRow(qc, "Clients/Acme", "Acme", conversation, null);
    await mute(qc, conversation, ["7:70:INBOX"], null);
    await unmute(qc, alone(one), ["7:70:INBOX"], null);
    await dismissFollowup(qc, conversation, ["7:70:INBOX"], null);
    expect(asked()).toEqual([
      { command: "file", verb: "archive", rows: [alone(one)] },
      { command: "file", verb: "trash", rows: [conversation] },
      { command: "move", to: "Clients/Acme", rows: [conversation] },
      { command: "mute", rows: [conversation] },
      { command: "unmute", rows: [alone(one)] },
      { command: "dismiss_follow_up", rows: [conversation] }]);
  });

  it("says when a snooze wakes, and which way a mark or Reply later goes", async () => {
    await snooze(qc, [alone(one)], { preset: "tomorrow" }, ["7:70:INBOX"], null);
    await snooze(qc, [conversation], { until: "2026-11-03T08:00:00" }, ["7:70:INBOX"], null);
    await unsnooze(qc, [alone(one)], ["7:70:INBOX"], null);
    await replyLater(qc, alone(one), null);
    await replyLaterDone(qc, conversation, ["7:70:INBOX"], null);
    await star(qc, conversation, false);
    await setSeen(qc, alone(one), true, false);
    expect(asked()).toEqual([
      { command: "snooze", rows: [alone(one)], when: { preset: "tomorrow" } },
      { command: "snooze", rows: [conversation], when: { until: "2026-11-03T08:00:00" } },
      { command: "unsnooze", rows: [alone(one)] },
      { command: "reply_later", on: true, rows: [alone(one)] },
      { command: "reply_later", on: false, rows: [conversation] },
      { command: "flag", flag: "flagged", on: false, rows: [conversation] },
      { command: "flag", flag: "seen", on: true, rows: [alone(one)] }]);
  });

  it("is one for every row marked, however many, each by the name its list gives it", async () => {
    const many = rows(1200), names = many.map(conversationsOf);
    await bulk(qc, "trash", many, conversationsOf, null);
    await bulk(qc, "unread", many, conversationsOf, null);
    await bulk(qc, "star", many, conversationsOf, null);
    await bulk(qc, "mute", many, conversationsOf, null);
    await moveMarked(qc, "Clients", "Clients", many, conversationsOf, null);
    expect(asked()).toEqual([
      { command: "file", verb: "trash", rows: names },
      { command: "flag", flag: "seen", on: false, rows: names },
      { command: "flag", flag: "flagged", on: true, rows: names },
      { command: "mute", rows: names },
      { command: "move", to: "Clients", rows: names }]);
  });
});

describe("what a verb says once it is done", () => {
  it("is what it did, and where the mail went where a person picked that, or filed it from a card", async () => {
    await fileRow(qc, "archive", alone(one), null);
    expect(toast).toHaveBeenLastCalledWith("Archived");
    await moveRow(qc, "Clients/Acme", "Acme", alone(one), null);
    expect(toast).toHaveBeenLastCalledWith("Moved to Acme");
    await fileRow(qc, "archive", alone(one), null, "card");
    expect(toast).toHaveBeenLastCalledWith("Archived · in the mailbox's Archive");
    vi.mocked(post).mockResolvedValueOnce(done({ count: 2, failed: 1, partial: true }));
    await fileRow(qc, "archive", conversation, null, "card");
    expect(toast).toHaveBeenLastCalledWith("Archived 2 of 3 — the rest stayed");
  });

  it("counts the rows of a selection: what went, those there was nothing of any more, and whether some of one stayed", async () => {
    await moveMarked(qc, "Clients", "Clients", rows(3), alone, null);
    expect(toast).toHaveBeenLastCalledWith("Moved 3 to Clients");
    vi.mocked(post).mockResolvedValueOnce(done({ count: 700, rows_failed: 500 }));
    await snooze(qc, rows(1200).map(alone), { preset: "tomorrow" }, [], null);
    expect(toast).toHaveBeenLastCalledWith("Snoozed 700, 500 failed");
    vi.mocked(post).mockResolvedValueOnce(done({ count: 4, failed: 1, partial: true }));
    await bulk(qc, "archive", rows(3), conversationsOf, null);
    expect(toast).toHaveBeenLastCalledWith("Archived 3 — some messages stayed");
    vi.mocked(post).mockResolvedValueOnce(done({ count: 2, rows_failed: 1 }));
    await bulk(qc, "read", rows(3), alone, null);
    expect(toast).toHaveBeenLastCalledWith("Updated 2, 1 failed");
    vi.mocked(post).mockResolvedValueOnce(done({ count: 1 })).mockResolvedValueOnce(done({ count: 2, rows_failed: 1 }));
    await bulk(qc, "mute", rows(2), conversationsOf, null);
    expect(toast).toHaveBeenLastCalledWith("Muted 1 thread");
    await bulk(qc, "mute", rows(3), conversationsOf, null);
    expect(toast).toHaveBeenLastCalledWith("Muted 2 threads, 1 failed");
  });

  it("is why, where the server won't, in its own words where a person can act on them", async () => {
    vi.mocked(post).mockRejectedValueOnce(new ApiError(404, { detail: "no such folder on this account" }));
    await moveRow(qc, "Gone", "Gone", alone(one), null);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t move: no such folder on this account");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(400, { detail: "bad snooze time" }));
    await snooze(qc, rows(2).map(alone), { until: "soon" }, [], null);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t snooze: bad snooze time");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(502, {}));
    await fileRow(qc, "trash", alone(one), null);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t delete");
  });
});

describe("Undo", () => {
  const undone = (over: Partial<CommandDone> = {}): CommandDone => ({ count: 1, failed: 0, rows_failed: 0, partial: false, filed: [], undone: "Archived", waiting_for_full_run: 0, ...over });

  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("is offered where the server says there is one, in the words of what it takes back", async () => {
    vi.mocked(post).mockResolvedValueOnce(done({ count: 3 }));
    await fileRow(qc, "archive", conversation, null);
    expect(undoFloat.shown.get()).toMatchObject({ words: "Archived 3" });
    takeOffer();
    vi.mocked(post).mockResolvedValueOnce({ ...undone(), undone: undefined } as unknown as CommandDone);
    await fileRow(qc, "archive", alone(one), null);
    expect(undoFloat.shown.get()).toBeNull();
  });

  it("is said to be under way once it has gone unanswered a while, as one of thousands does, until what came of it is said", async () => {
    vi.mocked(post).mockResolvedValueOnce(undone());
    await undo(qc);
    vi.advanceTimersByTime(5000);
    expect(toastUnderWay).not.toHaveBeenCalled();
    const answer = inFlight(), undoing = undo(qc);
    await vi.advanceTimersByTimeAsync(999);
    expect(toastUnderWay).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(toastUnderWay).toHaveBeenCalledExactlyOnceWith("Undoing…");
    vi.mocked(toast).mockReset();
    answer(undone({ count: 3000, undone: "Archived" }));
    await undoing;
    expect(toast).toHaveBeenCalledExactlyOnceWith("Archived undone");
  });

  it("takes back what stands offered, though another of a person's apps did something since, and then the last thing done", async () => {
    vi.mocked(post).mockResolvedValueOnce(done({ undo_group: "command:a" })).mockResolvedValue(undone());
    await fileRow(qc, "archive", alone(one), null);
    await undo(qc);
    expect(asked().at(-1)).toEqual({ command: "undo", group: "command:a" });
    expect(toast).toHaveBeenLastCalledWith("Archived undone");
    await undo(qc);                                  // nothing stands offered now
    expect(asked().at(-1)).toEqual({ command: "undo" });
    offerUndo("Swept 12 to Trash", "sweep:b");       // a sweep's, or a cleanup's, which are routes of their own
    vi.advanceTimersByTime(OFFERS_MS);               // the offer is over
    await undo(qc);
    expect(asked().at(-1)).toEqual({ command: "undo" });
  });

  it("takes back a verb still being answered once it has been, not what was done before it", async () => {
    offerUndo("Archived", "command:a");
    const answer = inFlight(), filing = fileRow(qc, "trash", alone(one), null);
    expect(undoFloat.shown.get()).toBeNull();       // from the click on, that is offered no more
    const undoing = undo(qc);
    await Promise.resolve();
    expect(asked()).toHaveLength(1);
    answer(done({ undo_group: "command:b" }));
    await Promise.all([filing, undoing]);
    expect(asked().at(-1)).toEqual({ command: "undo", group: "command:b" });
    expect(undoFloat.shown.get()).toBeNull();
    await fileRow(qc, "archive", alone(one), null);
    expect(undoFloat.shown.get()).toMatchObject({ words: "Archived" });
  });

  it("takes back the last of the verbs in flight, whichever is answered first", async () => {
    for (const order of [[0, 1], [1, 0]] as const) {
      const answers = [inFlight(), inFlight()];
      const filing = [fileRow(qc, "archive", alone(one), null), fileRow(qc, "trash", alone(one), null)], undoing = undo(qc);
      for (const i of order) {
        expect(undoFloat.shown.get()).toBeNull();
        answers[i]!(done({ undo_group: `command:${i}` }));
        await filing[i];
      }
      await undoing;
      expect(asked().at(-1), String(order)).toEqual({ command: "undo", group: "command:1" });
    }
  });

  it("takes nothing back where the verb it was pressed for came to nothing, and what was done before stays offered", async () => {
    offerUndo("Archived", "command:a");
    const answer = inFlight(), filing = fileRow(qc, "trash", alone(one), null), undoing = undo(qc);
    answer(new ApiError(502, {}));
    await Promise.all([filing, undoing]);
    expect(asked()).toHaveLength(1);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t delete");
    expect(undoFloat.shown.get()).toMatchObject({ words: "Archived" });
  });

  it("offers what one of two verbs did where the other came to nothing", async () => {
    for (const [first, second, words] of [[done({ undo_group: "command:a" }), new ApiError(502, {}), "Archived"], [new ApiError(502, {}), done(), "Trashed"]] as const) {
      const answers = [inFlight(), inFlight()];
      const filing = [fileRow(qc, "archive", alone(one), null), fileRow(qc, "trash", alone(one), null)];
      answers[0]!(first);
      answers[1]!(second);
      await Promise.all(filing);
      expect(undoFloat.shown.get()).toMatchObject({ words });
      takeOffer();
    }
  });

  it("isn't offered again of what was taken back, or ran out, by a verb with no Undo of its own", async () => {
    const answer = inFlight(), saving = replyLater(qc, alone(one), null);
    offerUndo("Archived", "command:a");
    vi.mocked(post).mockResolvedValue(undone());
    await undo(qc);
    answer(new ApiError(502, {}));
    await saving;
    expect(undoFloat.shown.get()).toBeNull();
    offerUndo("Archived", "command:b");
    vi.advanceTimersByTime(OFFERS_MS);
    vi.mocked(post).mockRejectedValueOnce(new ApiError(502, {}));
    await replyLater(qc, alone(one), null);
    expect(undoFloat.shown.get()).toMatchObject({ over: true });
  });

  it("offers again what stays to be tried again, so z asks for that and not what was done before it", async () => {
    offerUndo("Archived 3", "command:a");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(502, { detail: "Couldn’t undo: the mail server didn’t answer in time." }))
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockResolvedValueOnce(undone({ failed: 2 }))
      .mockRejectedValueOnce(new ApiError(404, { empty: true }));
    for (let i = 0; i < 3; i++) {
      await undo(qc);
      expect(undoFloat.shown.get()).toMatchObject({ words: "Archived 3" });
    }
    await undo(qc);
    expect(undoFloat.shown.get()).toBeNull();
    expect(asked()).toEqual(Array.from({ length: 4 }, () => ({ command: "undo", group: "command:a" })));
  });

  it("doesn't put what it failed to take back in place of what was done since", async () => {
    offerUndo("Archived", "command:a");
    let no: (e: Error) => void = () => undefined;
    vi.mocked(post).mockImplementationOnce(() => new Promise((_, fail) => { no = fail; }))
      .mockResolvedValueOnce(done({ undo_group: "command:b" })).mockResolvedValue(undone());
    const undoing = undo(qc);
    await fileRow(qc, "trash", alone(one), null);
    no(new ApiError(502, { detail: "Couldn’t undo: the mail server didn’t answer in time." }));
    await undoing;
    expect(undoFloat.shown.get()).toMatchObject({ words: "Trashed" });
    await undo(qc);
    expect(asked().at(-1)).toEqual({ command: "undo", group: "command:b" });
  });
  it("is offered again of what was done before a verb that came to nothing", async () => {
    offerUndo("Archived 3", "command:a");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(503, { detail: "the server is away" }));
    await fileRow(qc, "trash", alone(one), null);
    expect(undoFloat.shown.get()).toMatchObject({ words: "Archived 3" });
    await undo(qc);
    expect(asked().at(-1)).toEqual({ command: "undo", group: "command:a" });
  });
  it("says what of a group didn't go back, and that what read only kept waits for it to be off, not to press z again", async () => {
    vi.mocked(post).mockResolvedValueOnce(undone({ failed: 2, waiting_for_full_run: 2 }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("2 couldn’t be restored while read only is on — undo again once it’s off");
    vi.mocked(post).mockResolvedValueOnce(undone({ failed: 3, waiting_for_full_run: 1 }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("3 couldn’t be restored — 1 of them wait until read only is off");
    vi.mocked(post).mockResolvedValueOnce(undone({ failed: 2 }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("2 couldn’t be restored — press z to try again");
  });

  it("says there is nothing to undo, or why what there was couldn't be", async () => {
    vi.mocked(post).mockRejectedValueOnce(new ApiError(404, { empty: true }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("Nothing to undo");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(502, { detail: "Couldn’t undo: the mail server didn’t answer in time." }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t undo: the mail server didn’t answer in time.");
    vi.mocked(post).mockRejectedValueOnce(new ApiError(500, { detail: "request failed" }));
    await undo(qc);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t undo");
    expect(qc.removeQueries).not.toHaveBeenCalled();
  });
});

describe("a mark on a row", () => {
  it("shows at once, before the server has it, until its list has been read since, which says how it stands", async () => {
    const shown = listed(itself), answer = inFlight();
    const starring = star(qc, conversation, true);
    expect(shown()).toEqual([{ ...itself, flagged: true }]);
    expect(toast).not.toHaveBeenCalled();
    const meanwhile = listed(itself);            // read before the answer, it says how the row stood
    answer();
    await starring;
    expect(toast).toHaveBeenLastCalledWith("Starred");
    expect(shown()).toEqual([{ ...itself, flagged: true }]);
    expect(meanwhile()).toEqual([{ ...itself, flagged: true }]);
    expect(listed(itself)()).toEqual([itself]);
    expect(reads()).toEqual(["messages", "folders"]);
  });

  it("goes, and is said to have, when the server says no", async () => {
    const shown = listed(itself);
    vi.mocked(post).mockRejectedValue(new ApiError(500, {}));
    await setSeen(qc, alone(one), true, false);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t update");
    await star(qc, alone(one), true);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t star");
    await bulk(qc, "read", [itself], alone, null);
    expect(toast).toHaveBeenLastCalledWith("Couldn’t update");
    expect(shown()).toEqual([itself]);
  });
});

describe("a marked row filed on its own", () => {
  const filed = { id: "7:70:INBOX", ...one } as unknown as Row;
  const other = { id: "8:80:INBOX", key: 8, folder: "INBOX", uid: 80 } as unknown as Row;

  it("is no longer marked once it has gone, and the rest stay marked", async () => {
    toggleMark(filed);
    toggleMark(other);
    await fileRow(qc, "archive", alone(filed), null);
    expect(marked.get()).toEqual([other]);
  });
  it("is no longer marked, whichever of its conversation's messages it was marked by, unless its list keeps it", async () => {
    const [was, now] = [other, filed].map((r) => ({ ...r, account: A, threadId: "t1", whole: true })) as [Row, Row];
    toggleMark(was);
    await mute(qc, conversation, [now.id], null);
    expect(marked.get()).toEqual([]);
    toggleMark(was);
    await mute(qc, conversation, [], null);
    expect(marked.get()).toEqual([was]);
    toggleMark(now);
    expect(marked.get()).toEqual([]);
  });
  it("stays marked when it didn't go", async () => {
    vi.mocked(post).mockRejectedValue(new ApiError(502, {}));
    toggleMark(filed);
    await fileRow(qc, "archive", alone(filed), null);
    expect(marked.get()).toEqual([filed]);
  });
});

describe("the rows a verb takes off", () => {
  it("are gone at once, and what stayed is there again as its list is read after the answer", async () => {
    const [first, second, third] = rows(3) as [Row, Row, Row], shown = listed(first, second, third), answer = inFlight();
    const going = await renderHook(useGoing);
    let moving = Promise.resolve();
    await act(async () => { moving = moveMarked(qc, "Clients", "Clients", [first, second], alone, null); });
    expect(shown()).toEqual([third]);
    expect([...going.result]).toEqual([first.id, second.id]);       // the brief leaves them out too
    await act(async () => {
      answer(done({ count: 1, rows_failed: 1 }));
      await moving;
    });
    expect(shown()).toEqual([third]);
    expect(going.result.size).toBe(0);
    expect(listed(second, third)()).toEqual([second, third]);
  });

  it("are none of those a list goes on holding, as a search does what is muted", async () => {
    const [first, second] = rows(2) as [Row, Row], shown = listed(first, second), answer = inFlight();
    const muting = bulk(qc, "mute", [first, second], alone, null, true);
    expect(shown()).toEqual([first, second]);
    answer(done({ count: 2 }));
    await muting;
    expect(shown()).toEqual([first, second]);
  });
  it("are every copy the server took, a conversation's others among them", async () => {
    const other = { ...itself, id: "8:80:INBOX", key: 8, uid: 80 } as Row, shown = listed(itself, other);
    vi.mocked(post).mockResolvedValueOnce(done({ count: 2, filed: [one, { key: 8, folder: "INBOX", uid: 80 }] }));
    await fileRow(qc, "archive", conversation, null);
    expect(shown()).toEqual([]);
  });

  it("have the lists read again as each verb is answered, whatever else is in flight: an Undo may wait long on its server", async () => {
    const answer = inFlight(), undoing = undo(qc);
    await fileRow(qc, "archive", alone(one), null);
    expect(reads()).toEqual(["messages", "folders"]);
    await star(qc, conversation, true);
    expect(reads()).toEqual(["messages", "folders", "messages", "folders"]);
    answer();
    await undoing;
  });

  it("stay off the brief though its digest was being read as they were filed: it is read again", async () => {
    await fileRow(qc, "archive", alone(one), null, "card");
    expect(reads()).not.toContain("digest");
    vi.mocked(qc.isFetching).mockReturnValue(1);
    await fileRow(qc, "archive", alone(one), null, "card");
    expect(reads()).toContain("digest");
  });
});

describe("a change its server refuses after its answer", () => {
  const REFUSED = "Couldn’t archive — the server refused it";
  const said = () => vi.mocked(toast).mock.calls.map(([words]) => words);

  it("is said at once with nothing in flight", () => {
    givenBack(REFUSED);
    expect(said()).toEqual([REFUSED]);
  });

  it.each([
    ["a filing", "Archived", () => fileRow(qc, "archive", alone(one), null)],
    ["a star", "Starred", () => star(qc, alone(one), true)],
    ["marks on many rows", "Updated 3", () => bulk(qc, "read", rows(3), alone, null)],
    ["an Undo", "Action undone", () => undo(qc)],
  ])("waits for the answer of %s in flight, which it may be of, and is said last", async (_, words, ask) => {
    const answer = inFlight(), asking = ask();
    givenBack(REFUSED);
    expect(said()).toEqual([]);
    answer();
    await asking;
    expect(said()).toEqual([words, REFUSED]);
  });

  it("waits for the last answer where several are in flight, and what is done after it is as ever", async () => {
    const first = inFlight(), filing = fileRow(qc, "archive", alone(one), null);
    const last = inFlight(), starring = star(qc, conversation, true);
    givenBack(REFUSED);
    first();
    await filing;
    expect(said()).toEqual(["Archived"]);
    last();
    await starring;
    expect(said()).toEqual(["Archived", "Starred", REFUSED]);
    await fileRow(qc, "trash", alone(one), null);
    expect(said().slice(3)).toEqual(["Trashed"]);
  });
});

describe("an Undo with nothing left to take back", () => {
  // What the float offers to undo, by its words.
  const offered = () => undoFloat.shown.get()?.words ?? null;

  it("is offered no more, and any other still is", async () => {
    await fileRow(qc, "archive", alone(one), null);
    givenBack("Couldn’t archive — the server refused it");      // of some of what was filed: the rest went
    undoGone("command:0");                                      // filed before it
    expect(offered()).toBe("Archived");
    undoGone("command:1");
    expect(offered()).toBeNull();
    expect(takeOffer()).toBeNull();
  });

  it("isn't offered where that was heard before the filing was answered", async () => {
    const answer = inFlight(), filing = fileRow(qc, "archive", alone(one), null);
    undoGone("command:1");
    answer();
    await filing;
    expect(offered()).toBeNull();
  });

  it("isn't offered again as a verb asked since is refused", async () => {
    await fileRow(qc, "archive", alone(one), null);
    const no = inFlight(), filing = fileRow(qc, "trash", alone(one), null);
    undoGone("command:1");
    no(new Error("no"));
    await filing;
    expect(offered()).toBeNull();
  });
});

describe("a change read only refuses", () => {
  const WORDS = "Read only is on, so nothing was changed.";

  beforeEach(() => void vi.mocked(post).mockRejectedValue(new ApiError(409, { detail: "MailMind is running read-only", read_only: true })));

  it("says so in the page's words, whatever was asked, and the rows come back", async () => {
    const all = [itself, ...rows(3)], shown = listed(...all);
    const tries = [
      () => fileRow(qc, "archive", alone(one), null),
      () => moveRow(qc, "Clients", "Clients", alone(one), null),
      () => snooze(qc, [alone(one)], { preset: "tomorrow" }, ["7:70:INBOX"], null),
      () => moveMarked(qc, "Clients", "Clients", rows(3), alone, null),
      () => bulk(qc, "archive", rows(3), alone, null),
      () => bulk(qc, "star", rows(3), alone, null),
      () => bulk(qc, "mute", rows(2), conversationsOf, null),
      () => star(qc, alone(one), true),
      () => setSeen(qc, alone(one), true, false),
      () => undo(qc),
    ];
    for (const attempt of tries) {
      vi.mocked(toast).mockReset();
      await attempt();
      expect(vi.mocked(toast).mock.calls).toEqual([[WORDS]]);
      expect(shown()).toEqual(all);
    }
  });

  it("leaves an Undo that would reach a server on the stack: a conversation read stays as it was", async () => {
    await undo(qc);
    expect(qc.removeQueries).not.toHaveBeenCalled();
  });
});

describe("opening a message", () => {
  const read: Command = { command: "opened", rows: [alone(one)] };

  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("marks it read after a moment on it", async () => {
    armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(1200);
    expect(asked()).toEqual([read]);
  });

  it("doesn't take back a mark a person put on it meanwhile", async () => {
    armDwell(qc, one);
    await setSeen(qc, alone(one), false, true);
    await vi.advanceTimersByTimeAsync(5000);
    expect(asked()).toEqual([{ command: "flag", flag: "seen", on: false, rows: [alone(one)] }]);
  });

  it("says nothing where the core won't, as nobody asked for it, and shows the row as it was", async () => {
    vi.mocked(post).mockRejectedValue(new ApiError(502, { detail: "no" }));
    const shown = listed(itself);
    markOpenedRead(qc, one);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown()).toEqual([itself]);
    expect(toast).not.toHaveBeenCalled();
  });

  it("asks no server to mark it read while read only is on, which would refuse it, and leaves its row as it was", async () => {
    const shown = listed(itself);
    readOnly.set(true);
    armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(5000);
    markOpenedRead(qc, one);              // a conversation's member, opened
    expect(post).not.toHaveBeenCalled();
    expect(shown()).toEqual([itself]);
  });

  it("asks no server to mark it read before the digest has said whether read only is on, as after a reload", async () => {
    const shown = listed(itself);
    readOnly.set(null);
    armDwell(qc, one);
    await vi.advanceTimersByTimeAsync(5000);
    markOpenedRead(qc, one);
    expect(post).not.toHaveBeenCalled();
    expect(shown()).toEqual([itself]);
    readOnly.set(false);                  // the digest says read only is off
    markOpenedRead(qc, one);
    expect(asked()).toEqual([read]);
  });
});
