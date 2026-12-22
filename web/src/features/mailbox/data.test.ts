import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListSource } from "../../app/route";
import { ApiError } from "../../lib/api/client";
import type { MailList, MailTab, MessageRow, OpenedList, RowName, RowsShown, ViewBatch } from "../../lib/contract";
import { alone, conversationOf, type Copy } from "../../lib/copy";
import { cleanup, renderHook, testClient, waitFor } from "../../lib/testing/renderHook";

const api = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn(), scope: "all" }));
vi.mock("../../lib/api/client", async (real) => ({ ...(await real<typeof import("../../lib/api/client")>()), get: api.get, post: api.post }));
vi.mock("../../lib/prefs", async () => {
  const { createStore } = await import("../../lib/store");
  const scope = createStore("all");
  return { pref: () => ({ ...scope, get: () => api.scope, useValue: () => api.scope }) };
});

const A = "ada@example.test";
const asked = () => api.get.mock.calls.map(([path]) => path as string);
const posted = () => api.post.mock.calls.map(([path, body]) => [path as string, body as object]);
// A row of a held list, as the core's contract says one.
const viewRow = (key: number, over: Partial<MessageRow> = {}): MessageRow => ({
  key, account: A, folder: "INBOX", uid: key * 10, sender: "Bo", sender_address: "bo@example.test", sent_to: [], sent_to_more: 0,
  subject: `s${key}`, snippet: "", date: 0, when: "9:00", unread: true, flagged: false, attachment: false, junk: false, thread: "",
  count: 1, thread_count: 1, whole: false, needs_you: false, reply_worthy: false, action: "", summary: "", bucket: null, ...over,
});
// A view's batch: the rows from `first` it sends, and what it holds.
const batch = (first: number, keys: number[], held: [number, number], total: number): ViewBatch =>
  ({ total, held_first: held[0], held_count: held[1], ranges: [{ first, rows: keys.map((k) => viewRow(k)) }] });
// What opening a list answers: its view, with its first batch.
const opened = (view: number, batch: ViewBatch, more: Partial<OpenedList> = {}): OpenedList => ({ view, batch, sync: "done", leaves_out: { snoozed: true, muted: true }, ...more });
// What opening `list` asks, at its top unless `shown` says where.
const asking = (list: MailList, shown: RowsShown = { first: 0, count: 50 }, more: object = {}) => ["/api/view/open", { list, ...more, shown }];

const load = async () => {
  vi.resetModules();
  return import("./data");
};

beforeEach(() => {
  api.get.mockReset();
  api.post.mockReset();
  api.scope = "all";
});
afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

describe("making a body ready before it opens", () => {
  const copy: Copy = { key: 7, folder: "INBOX", uid: 70 };

  it("asks once a page for each copy", async () => {
    const { warmBody } = await load();
    api.get.mockResolvedValue({ prefetched: true });
    await warmBody(copy);
    await warmBody(copy);
    expect(asked()).toEqual(["/api/message/body?key=7&folder=INBOX&uid=70&prefetch=1"]);
  });
  it("asks again for one the server skipped, or that failed", async () => {
    const { warmBody } = await load();
    api.get.mockResolvedValueOnce({ prefetched: false }).mockRejectedValueOnce(new Error("down")).mockResolvedValue({ prefetched: true });
    await warmBody(copy);
    await warmBody(copy);
    await warmBody(copy);
    await warmBody(copy);
    expect(asked()).toHaveLength(3);
  });
  it("warms a conversation's newest dozen, newest first, one at a time", async () => {
    const { warmMembers } = await load();
    const members = Array.from({ length: 15 }, (_, i): Copy => ({ key: i + 1, folder: "INBOX", uid: i + 1 }));
    let inFlight = 0, most = 0;
    api.get.mockImplementation(async () => {
      most = Math.max(most, ++inFlight);
      await Promise.resolve();
      inFlight--;
      return { prefetched: true };
    });
    await warmMembers(members, () => true);
    expect(asked().map((p) => Number(/key=(\d+)/.exec(p)![1]))).toEqual([15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4]);
    expect(most).toBe(1);
  });
  it("stops warming once the conversation is no longer wanted", async () => {
    const { warmMembers } = await load();
    api.get.mockResolvedValue({ prefetched: true });
    let left = 2;
    await warmMembers([1, 2, 3, 4].map((k): Copy => ({ key: k, folder: "INBOX", uid: k })), () => left-- > 0);
    expect(asked()).toHaveLength(2);
  });
});

describe("a list", () => {
  type Props = { source: ListSource | null; only?: MailTab | null; kept?: RowName | null };
  async function listing(source: ListSource | null, grouped = false, only: MailTab | null = null, kept: RowName | null = null) {
    const { useMessages } = await load();
    const client = testClient();
    const r = await renderHook((p: Props) => useMessages(p.source, grouped, p.only ?? null, p.kept ?? null), { props: { source, only, kept }, client });
    return { r, client, settled: () => waitFor(() => expect(r.result.isSuccess || r.result.isError).toBe(true)) };
  }
  const inbox: ListSource = { kind: "folder", account: A, folder: "INBOX" };
  const keys = (rows: { key: number }[]) => rows.map((row) => row.key);
  // A view's batch of `n` rows from `first`, their keys counting on from there, holding `held` (its first and how many).
  const from = (first: number, n: number, held: [number, number], total: number) =>
    batch(first, Array.from({ length: n }, (_, i) => first + i + 1), held, total);
  const placesFrom = (first: number, n: number) => Array.from({ length: n }, (_, i) => first + i);

  it("opens a real folder as the core's view, at its top, as conversations when grouped, and says whether it is still syncing", async () => {
    api.post.mockResolvedValue(opened(1, batch(0, [1, 2], [0, 2], 2), { sync: "syncing" }));
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "Lists" }, true);
    await settled();
    expect(posted()).toEqual([asking({ kind: "folder", account: A, folder: "Lists", grouped: true })]);
    expect(asked()).toEqual([]);
    expect(r.result.rows.map((row) => [row.id, row.at])).toEqual([["1:10:INBOX", 0], ["2:20:INBOX", 1]]);
    expect(r.result).toMatchObject({ syncing: true, syncFailed: false, catchingUp: false });
    expect(r.result.held).toMatchObject({ view: 1, total: 2 });
  });
  it("opens an Inbox tab as a view of its own, which holds the row open in the reader where it stands", async () => {
    const counts = { everything: 9, needs_you: 1, unread: 4 };
    api.post.mockResolvedValue(opened(1, batch(0, [1], [0, 1], 1), { counts }));
    const kept = conversationOf({ key: 7, folder: "INBOX", uid: 70 }, A, "t7");
    const { r, settled } = await listing(inbox, false, "needs_you", kept);
    await settled();
    expect(posted()).toEqual([asking({ kind: "folder", account: A, folder: "INBOX", grouped: false, only: "needs_you" }, { first: 0, count: 50 }, { keep: kept })]);
    expect(r.result.held!.counts).toEqual(counts);
  });
  it("opens nothing again as another copy opens: the tab keeps the one it held until it is read again", async () => {
    api.post.mockResolvedValue(opened(1, batch(0, [1], [0, 1], 1)));
    const { r, settled } = await listing(inbox, false, "unread", alone({ key: 1, folder: "INBOX", uid: 10 }));
    await settled();
    await r.rerender({ source: inbox, only: "unread", kept: alone({ key: 2, folder: "INBOX", uid: 20 }) });
    expect(posted()).toHaveLength(1);
  });
  it("shows another tab's rows of the same list until its own come, but never another list's", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, [1, 2], [0, 2], 2)))
      .mockImplementation(() => new Promise((done) => { answer = done; }));
    const { r, settled } = await listing(inbox, false, "everything");
    await settled();
    await r.rerender({ source: inbox, only: "unread", kept: null });
    expect(keys(r.result.rows)).toEqual([1, 2]);
    await act(async () => answer(opened(2, batch(0, [2], [0, 1], 1))));
    await waitFor(() => expect(keys(r.result.rows)).toEqual([2]));
    await r.rerender({ source: { kind: "folder", account: A, folder: "Lists" }, only: null, kept: null });
    expect(r.result.rows).toEqual([]);
  });
  it("says what it shows as it scrolls: the view sends the rows it lacks, and the page lets go of the rest", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockResolvedValueOnce({ batch: from(150, 150, [150, 150], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(200, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(150));
    expect(posted()[1]).toEqual(["/api/view/show", { view: 1, shown: { first: 200, count: 20 } }]);
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(150, 150));
  });
  it("asks one window at a time, and of those asked meanwhile only the last", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValueOnce({ batch: from(200, 150, [200, 150], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => {
      r.result.show(60, 20);
      r.result.show(150, 20);
      r.result.show(250, 20);
    });
    expect(posted()).toHaveLength(2);
    await act(async () => answer({ batch: from(100, 50, [0, 150], 1000) }));
    await waitFor(() => expect(r.result.held!.first).toBe(200));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, shown: { first: 60, count: 20 } }, { view: 1, shown: { first: 250, count: 20 } }]);
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(200, 150));
  });
  it("gives the row at a place the page doesn't hold once the window from it is in, after any window asked before it", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValueOnce({ batch: from(450, 100, [450, 100], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    let found: { at?: number } | undefined;
    await act(async () => {
      r.result.show(300, 20);
      void r.result.rowAt(500).then((row) => { found = row; });
    });
    expect(found).toBeUndefined();
    await act(async () => answer({ batch: from(250, 100, [250, 100], 1000) }));
    await waitFor(() => expect(found?.at).toBe(500));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, shown: { first: 300, count: 20 } }, { view: 1, shown: { first: 500, count: 1 } }]);
  });
  it("gives no row on its way out of the list, which the page doesn't show", async () => {
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead");
    await act(async () => { showAhead(client, ["2:20:INBOX"]); });
    expect(await r.result.rowAt(1)).toBeUndefined();
    expect((await r.result.rowAt(2))?.key).toBe(3);
  });
  it("gives the row a move asked for though the list said it shows another window while it was on its way", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(900, 100, [900, 100], 1000)))
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValue({ batch: from(900, 100, [900, 100], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    let found: { at?: number } | undefined;
    await act(async () => {
      void r.result.rowAt(1).then((row) => { found = row; });
      r.result.show(950, 20);              // the list, still scrolled to its end
    });
    await act(async () => answer({ batch: from(0, 100, [0, 100], 1000) }));
    await waitFor(() => expect(found?.at).toBe(1));
    await waitFor(() => expect(r.result.held!.first).toBe(0));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, shown: { first: 1, count: 1 } }]);
    await act(async () => r.result.show(950, 20));     // once it is in, the list says what it shows again
    await waitFor(() => expect(r.result.held!.first).toBe(900));
  });
  it("asks nothing for the window it was last served", async () => {
    api.post.mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)));
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(0, 50));
    expect(posted()).toHaveLength(1);
  });
  it("opens the list again at the window shown where its view is gone, and says nothing of the sync then", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000), { sync: "syncing" }))
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockResolvedValueOnce(opened(2, from(400, 150, [400, 150], 990), { sync: "syncing" }))
      .mockResolvedValue(null);
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(500, 20));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(posted()[2]).toEqual(asking({ kind: "folder", account: A, folder: "INBOX", grouped: false }, { first: 500, count: 20 }));
    expect(r.result).toMatchObject({ syncing: false, held: { total: 990, first: 400 } });
  });
  it("opens the list again where a batch would leave the page lacking rows the view thinks it has", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockResolvedValueOnce({ batch: from(200, 100, [150, 150], 1000) })      // 150 to 200 never came
      .mockResolvedValueOnce(opened(2, from(150, 150, [150, 150], 1000)))
      .mockResolvedValue(null);
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(200, 20));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(150, 150));
  });
  it("leaves a row out from a person's click, whatever window comes, until its view has heard the change after the answer", async () => {
    let answer: (v: object) => void = () => undefined;
    const waits = () => new Promise((done) => { answer = done; });
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockImplementationOnce(waits)
      .mockResolvedValueOnce({ batch: null })
      .mockImplementationOnce(waits);
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    const at = () => r.result.rows.map((row) => row.at);
    await act(async () => r.result.show(100, 20));
    let leaving: ReturnType<typeof showAhead> | undefined;
    await act(async () => { leaving = showAhead(client, [r.result.rows[60]!.id]); });
    expect([...r.result.gone]).toEqual(["61:610:INBOX"]);
    await act(async () => answer({ batch: from(100, 100, [50, 150], 1000) }));
    await waitFor(() => expect(r.result.held!.first).toBe(50));
    expect(at()).toEqual(placesFrom(50, 150).filter((place) => place !== 60));
    await act(async () => listsChanged(client));                 // an event's: the view still lists it, as the command is on its way
    await waitFor(() => expect(posted()).toHaveLength(3));
    expect(at()).not.toContain(60);
    await act(async () => leaving!.taken());
    await act(async () => listsChanged(client));
    await waitFor(() => expect(posted()).toHaveLength(4));
    expect(at()).not.toContain(60);
    await act(async () => answer({ batch: { total: 999, held_first: 50, held_count: 149, ranges: [], moved: [{ from: 50, to: 50, count: 10 }, { from: 61, to: 60, count: 139 }] } }));
    await waitFor(() => expect(r.result.held!.total).toBe(999));
    expect(at()).toEqual(placesFrom(50, 149));
    expect(keys(r.result.rows)).not.toContain(61);
  });
  it("shows a row the server gave back again, though its view has nothing to say of it", async () => {
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    let leaving: ReturnType<typeof showAhead> | undefined;
    await act(async () => { leaving = showAhead(client, [r.result.rows[1]!.id]); });
    await act(async () => leaving!.taken());
    expect(keys(r.result.rows)).toEqual([1, 3]);
    await act(async () => listsChanged(client));                 // refused before its view was asked: nothing moved
    await waitFor(() => expect(keys(r.result.rows)).toEqual([1, 2, 3]));
  });
  it.each(["hears a change", "is opened again"])("leaves a filed row out though a reading begun before the answer comes after it, as the list %s", async (how) => {
    let answer: (v: object) => void = () => undefined;
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    const { read } = r.result.held!;
    let leaving: ReturnType<typeof showAhead> | undefined;
    await act(async () => { leaving = showAhead(client, ["1:10:INBOX"]); });
    await act(async () => (how === "is opened again" ? void client.invalidateQueries({ queryKey: ["messages"] }) : listsChanged(client)));
    await act(async () => leaving!.taken());
    await act(async () => answer(how === "is opened again" ? opened(2, from(0, 3, [0, 3], 3)) : { batch: null }));
    await waitFor(() => expect(r.result.held!.read).toBeGreaterThan(read));
    expect(keys(r.result.rows)).toEqual([2, 3]);
  });
  it("leaves a filed row out of every list it keeps, whatever is filed after it, until that list has been read since", async () => {
    let views = 0;
    api.post.mockImplementation(async (path: string) => (path === "/api/view/open" ? opened(++views, from(0, 3, [0, 3], 3)) : { batch: null }));
    const { r, client, settled } = await listing(inbox);
    await settled();
    await r.rerender({ source: { kind: "folder", account: A, folder: "Lists" }, only: null, kept: null });
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    await act(async () => showAhead(client, ["1:10:INBOX"]).taken());
    await act(async () => listsChanged(client));                 // the list on screen is read since, the Inbox not
    await waitFor(() => expect(keys(r.result.rows)).toEqual([1, 2, 3]));
    await act(async () => { showAhead(client, ["2:20:INBOX"]); });
    api.post.mockImplementation(() => new Promise(() => undefined));
    await r.rerender({ source: inbox, only: null, kept: null });
    expect(keys(r.result.rows)).toEqual([3]);
  });
  it("leaves a filed row out of a list being opened since before it was answered, whatever is filed after it", async () => {
    let open: (v: object) => void = () => undefined;
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockImplementationOnce(() => new Promise((done) => { open = done; }))
      .mockResolvedValueOnce({ batch: { total: 2, held_first: 0, held_count: 2, ranges: [], moved: [{ from: 1, to: 0, count: 2 }] } })
      .mockImplementation(() => new Promise(() => undefined));
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    await act(async () => void client.invalidateQueries({ queryKey: ["messages"] }));
    await act(async () => showAhead(client, ["1:10:INBOX"]).taken());
    await act(async () => listsChanged(client));                 // the view kept hears it, and the one being opened may not have
    await waitFor(() => expect(r.result.held!.total).toBe(2));
    await act(async () => { showAhead(client, ["2:20:INBOX"]); });
    await act(async () => open(opened(2, from(0, 3, [0, 3], 3))));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(keys(r.result.rows)).toEqual([3]);
  });
  it("hears, once it is open again, what changed while it was being opened: a row filed and put back meanwhile is there", async () => {
    let open: (v: object) => void = () => undefined;
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockImplementationOnce(() => new Promise((done) => { open = done; }))
      .mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { listsChanged } = await import("./data");
    await act(async () => void client.invalidateQueries({ queryKey: ["messages"] }));
    await act(async () => showAhead(client, ["2:20:INBOX"]).taken());
    await act(async () => listsChanged(client));                 // its view hears it was put back
    await waitFor(() => expect(keys(r.result.rows)).toEqual([1, 2, 3]));
    await act(async () => open(opened(2, from(0, 3, [0, 3], 3))));
    await waitFor(() => expect(posted().at(-1)).toEqual(["/api/view/hear", { view: 2 }]));
    await waitFor(() => expect(keys(r.result.rows)).toEqual([1, 2, 3]));
  });
  it.each(["syncing", "catching_up"] as const)("opens again where its folder was read as it was being opened, whose answer says it is %s", async (sync) => {
    let open: (v: object) => void = () => undefined;
    api.post.mockImplementationOnce(() => new Promise((done) => { open = done; })).mockResolvedValue(opened(2, from(0, 3, [0, 3], 3)));
    const { r, client } = await listing(inbox);
    const { listsChanged } = await import("./data");
    await act(async () => listsChanged(client));                 // the folder's end, heard before the answer
    await act(async () => open(opened(1, from(0, 2, [0, 2], 2), { sync })));
    await waitFor(() => expect(r.result.held?.view).toBe(2));
    expect([r.result.syncing, r.result.catchingUp, keys(r.result.rows)]).toEqual([false, false, [1, 2, 3]]);
  });
  it("come back to after a change, is opened again and has the view it had hear nothing", async () => {
    let views = 0;
    api.post.mockImplementation(async (path: string) => (path === "/api/view/open" ? opened(++views, from(0, 3, [0, 3], 3)) : { batch: null }));
    const { r, client, settled } = await listing(inbox);
    await settled();
    await r.rerender({ source: { kind: "folder", account: A, folder: "Lists" }, only: null, kept: null });
    await waitFor(() => expect(r.result.held?.view).toBe(2));
    const { listsChanged } = await import("./data");
    await act(async () => listsChanged(client));
    await waitFor(() => expect(posted().at(-1)).toEqual(["/api/view/hear", { view: 2 }]));
    const before = posted().length;
    await r.rerender({ source: inbox, only: null, kept: null });
    await waitFor(() => expect(r.result.held?.view).toBe(3));
    await waitFor(() => expect(posted().slice(before).map(([path]) => path)).toEqual(["/api/view/open", "/api/view/close"]));
  });
  it("draws nothing for a change that moved nothing, though something was filed before", async () => {
    api.post.mockResolvedValueOnce(opened(1, from(0, 3, [0, 3], 3))).mockResolvedValue({ batch: null });
    const { client, settled } = await listing(inbox);
    await settled();
    const { showAhead } = await import("./ahead"), { hearChange } = await import("./data");
    const { queryKey } = client.getQueryCache().find({ queryKey: ["messages"], exact: false })!;
    await act(async () => showAhead(client, ["9:90:INBOX"]).taken());
    await act(() => hearChange(client, queryKey));               // read since, so nothing is shown ahead of it any more
    const held = client.getQueryData(queryKey);
    await act(() => hearChange(client, queryKey));
    expect(posted()).toHaveLength(3);
    expect(client.getQueryData(queryKey)).toBe(held);
  });
  it("opens again, as the event stream asks it to read the list again, at the window it shows", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockResolvedValueOnce({ batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce(opened(2, from(300, 150, [300, 150], 1001)))
      .mockResolvedValue(null);
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await act(async () => client.invalidateQueries({ queryKey: ["messages"] }));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(posted()[2]).toEqual(asking({ kind: "folder", account: A, folder: "INBOX", grouped: false }, { first: 350, count: 20 }));
  });
  it("keeps open the view of the read asked last, though one asked before it answers after it", async () => {
    let first: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockImplementationOnce(() => new Promise((done) => { first = done; }))
      .mockResolvedValueOnce(opened(3, from(0, 100, [0, 100], 999)))
      .mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => {
      void client.invalidateQueries({ queryKey: ["messages"] });      // as the server answers a filing
      void client.invalidateQueries({ queryKey: ["messages"] });      // and as its event says the list changed
    });
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    await act(async () => first(opened(2, from(0, 100, [0, 100], 999))));
    const closed = () => posted().filter(([path]) => path === "/api/view/close").map(([, body]) => body);
    await waitFor(() => expect(closed()).toEqual([{ view: 1 }, { view: 2 }]));
    expect(r.result.held!.view).toBe(3);
    await act(async () => r.result.show(10, 20));
    expect(posted().at(-1)).toEqual(["/api/view/show", { view: 3, shown: { first: 10, count: 20 } }]);
  });
  it("lets the open it made where its view was gone go, where the list was read again meanwhile", async () => {
    let reopened: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockImplementationOnce(() => new Promise((done) => { reopened = done; }))
      .mockResolvedValueOnce(opened(3, from(0, 100, [0, 100], 1000)))
      .mockResolvedValue({ batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(10, 20));
    await waitFor(() => expect(posted()).toHaveLength(3));
    await act(async () => client.invalidateQueries({ queryKey: ["messages"] }));
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    await act(async () => reopened(opened(2, from(0, 100, [0, 100], 1000))));
    const closed = () => posted().filter(([path]) => path === "/api/view/close").map(([, body]) => body);
    await waitFor(() => expect(closed()).toEqual([{ view: 1 }, { view: 2 }]));
    expect(r.result.held!.view).toBe(3);
  });
  describe("hearing that it may have changed", () => {
    const heard = async () => (await import("./data")).listsChanged;
    const arrived = viewRow(5000, { subject: "new" });
    // What a view sends once it heard mail land on top: the rows the page holds moved down one, and the new one.
    const landed = (held: [number, number], total: number) =>
      ({ total, held_first: held[0], held_count: held[1], ranges: [{ first: held[0], rows: [arrived] }], moved: [{ from: held[0], to: held[0] + 1, count: held[1] - 1 }] });

    it("asks its view to hear it, and takes only what moved, without opening the list again", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
        .mockResolvedValueOnce({ batch: landed([0, 100], 1001) });
      const { r, client, settled } = await listing(inbox);
      await settled();
      const listsChanged = await heard();
      await act(async () => listsChanged(client));
      await waitFor(() => expect(r.result.held!.total).toBe(1001));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/hear"]);
      expect(posted()[1]).toEqual(["/api/view/hear", { view: 1 }]);
      expect(keys(r.result.rows).slice(0, 3)).toEqual([5000, 1, 2]);
      expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(0, 100));
      expect(r.result.held!.view).toBe(1);
    });
    it("opens a list whose folder couldn't be read again for a person's own change, and never for the stream's word", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, batch(0, [], [0, 0], 0), { sync: "failed" }))
        .mockResolvedValueOnce({ batch: null })
        .mockResolvedValue(opened(2, from(0, 100, [0, 100], 1000)));
      const { r, client, settled } = await listing(inbox);
      await settled();
      expect(r.result.syncFailed).toBe(true);
      const listsChanged = await heard();
      await act(async () => listsChanged(client));
      await waitFor(() => expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/hear"]));
      expect(r.result.syncFailed).toBe(true);
      await act(async () => listsChanged(client, undefined, true));
      await waitFor(() => expect(r.result.held!.total).toBe(1000));
      expect(r.result.syncFailed).toBe(false);
    });
    it("takes how many each of its tabs holds now", async () => {
      const counts = { everything: 1000, needs_you: 4, unread: 9 };
      api.post
        .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000), { counts }))
        .mockResolvedValueOnce({ batch: null, counts: { ...counts, unread: 8 } });
      const { r, client, settled } = await listing(inbox, false, "everything");
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(r.result.held!.counts!.unread).toBe(8));
      expect(r.result.rows).toHaveLength(100);
    });
    it("tells a tab's view the row open in the reader now, though another was open as the tab opened", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, batch(0, [1, 2], [0, 2], 2)))
        .mockResolvedValue({ batch: null });
      const { r, client, settled } = await listing(inbox, false, "unread");
      await settled();
      const now = alone({ key: 2, folder: "INBOX", uid: 20 });
      await r.rerender({ source: inbox, only: "unread", kept: now });          // the reader opens a row: nothing opens again
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(2));
      expect(posted()[1]).toEqual(["/api/view/hear", { view: 1, keep: now }]);
      await r.rerender({ source: inbox, only: "unread", kept: null });         // and closes: the tab holds nothing more
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(3));
      expect(posted()[2]).toEqual(["/api/view/hear", { view: 1 }]);
    });
    it("tells a list that isn't a tab of no row to hold", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, batch(0, [1, 2], [0, 2], 2)))
        .mockResolvedValue({ batch: null });
      const { client, settled } = await listing(inbox, false, null, alone({ key: 2, folder: "INBOX", uid: 20 }));
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(2));
      expect(posted()[1]).toEqual(["/api/view/hear", { view: 1 }]);
    });
    it("hears it after the window on its way, each taken on the rows the one before left", async () => {
      let answer: (v: object) => void = () => undefined;
      api.post
        .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
        .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
        .mockResolvedValueOnce({ batch: landed([0, 150], 1001) });
      const { r, client, settled } = await listing(inbox);
      await settled();
      await act(async () => r.result.show(60, 20));
      await act(async () => (await heard())(client));
      expect(posted()).toHaveLength(2);                                     // the change waits for the window
      await act(async () => answer({ batch: from(100, 50, [0, 150], 1000) }));
      await waitFor(() => expect(r.result.held!.total).toBe(1001));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/show", "/api/view/hear"]);
      expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(0, 150));
      expect(keys(r.result.rows).slice(0, 2)).toEqual([5000, 1]);
    });
    it("opens the list again at the window it shows where its view is gone", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
        .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
        .mockResolvedValueOnce(opened(2, from(0, 100, [0, 100], 1001)))
        .mockResolvedValue(null);
      const { r, client, settled } = await listing(inbox);
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(r.result.held!.view).toBe(2));
      expect(posted()[2]).toEqual(asking({ kind: "folder", account: A, folder: "INBOX", grouped: false }));
    });
    it("opens again, rather than hear it, while its folder is still being read: opened again, it says how that went", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, batch(0, [], [0, 0], 0), { sync: "syncing" }))
        .mockResolvedValueOnce(opened(2, from(0, 100, [0, 100], 100)))
        .mockResolvedValue(null);
      const { r, client, settled } = await listing(inbox);
      await settled();
      expect(r.result.syncing).toBe(true);
      await act(async () => (await heard())(client));
      await waitFor(() => expect(r.result.held!.view).toBe(2));
      expect(r.result.syncing).toBe(false);
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/open", "/api/view/close"]);
    });
    it("hears it from its view for a view that isn't a folder too", async () => {
      api.post
        .mockResolvedValueOnce(opened(1, batch(0, [1, 2], [0, 2], 2)))
        .mockResolvedValueOnce({ batch: { ...landed([0, 3], 3), ranges: [{ first: 0, rows: [arrived] }], moved: [{ from: 0, to: 1, count: 2 }] } });
      const { r, client, settled } = await listing({ kind: "folder", account: A, folder: "__snoozed__" });
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(keys(r.result.rows)).toEqual([5000, 1, 2]));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/hear"]);
      expect(api.get).not.toHaveBeenCalled();
    });
  });
  it("opens at its top again, come back to from another list, rather than where it was scrolled", async () => {
    const lists: ListSource = { kind: "folder", account: A, folder: "Lists" };
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockResolvedValueOnce({ batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce(opened(2, batch(0, [1, 2], [0, 2], 2)))
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValue(null);
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await r.rerender({ source: lists, only: null, kept: null });
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    await r.rerender({ source: inbox, only: null, kept: null });
    expect(r.result.rows).toEqual([]);          // nothing of where it was scrolled shows first
    await act(async () => answer(opened(3, from(0, 100, [0, 100], 1000))));
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    expect(posted()[3]).toEqual(asking({ kind: "folder", account: A, folder: "INBOX", grouped: false }));
    expect(r.result.rows[0]!.at).toBe(0);
  });
  it("keeps where it was scrolled as it goes to another of its tabs and back", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 1000)))
      .mockResolvedValueOnce({ batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce(opened(2, batch(0, [1, 2], [0, 2], 2)))
      .mockResolvedValueOnce(opened(3, from(300, 150, [300, 150], 1000)))
      .mockResolvedValue(null);
    const { r, settled } = await listing(inbox, false, "everything");
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await r.rerender({ source: inbox, only: "unread", kept: null });
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    await r.rerender({ source: inbox, only: "everything", kept: null });
    expect(r.result.held!.first).toBe(300);
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    expect(posted()[3]).toEqual(asking({ kind: "folder", account: A, folder: "INBOX", grouped: false, only: "everything" }, { first: 350, count: 20 }));
  });
  it("opens a view that isn't a folder as the core's view, of one account", async () => {
    api.post.mockResolvedValue(opened(1, batch(0, [1], [0, 1], 1)));
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "__muted__" });
    await settled();
    expect(posted()).toEqual([asking({ kind: "muted", account: A })]);
    expect(asked()).toEqual([]);
    expect(r.result).toMatchObject({ held: { view: 1, total: 1 } });
    expect(r.result.rows[0]).toMatchObject({ key: 1, at: 0 });
  });
  it("opens one over every account with no account named, and shows more as it scrolls rather than a page at a time", async () => {
    api.post
      .mockResolvedValueOnce(opened(1, from(0, 100, [0, 100], 300)))
      .mockResolvedValueOnce({ batch: from(100, 100, [0, 200], 300) });
    const { r, settled } = await listing({ kind: "across", folder: "__snoozed__" });
    await settled();
    expect(posted()[0]).toEqual(asking({ kind: "snoozed" }));
    await act(async () => r.result.show(80, 20));
    await waitFor(() => expect(r.result.rows).toHaveLength(200));
    expect(posted()[1]).toEqual(["/api/view/show", { view: 1, shown: { first: 80, count: 20 } }]);
  });
  it("opens every Inbox as one view for All inboxes", async () => {
    api.post.mockResolvedValue(opened(1, batch(0, [1], [0, 1], 1), { sync: "syncing" }));
    const { r, settled } = await listing({ kind: "allInboxes" }, false, "unread");
    await settled();
    expect(posted()).toEqual([asking({ kind: "inboxes", grouped: false, only: "unread" })]);
    expect(r.result).toMatchObject({ syncing: true, syncFailed: false });
  });
  it("reads nothing for Documents or the Screener, which list on their own, nor with nowhere to be", async () => {
    for (const source of [{ kind: "documents" }, { kind: "folder", account: A, folder: "__screener__" }, null] as (ListSource | null)[]) {
      const { r } = await listing(source);
      expect(r.result.isFetching).toBe(false);
    }
    expect(asked()).toEqual([]);
    expect(posted()).toEqual([]);
  });
});

describe("a search", () => {
  async function searching(source: ListSource) {
    const { useMessages } = await load();
    const r = await renderHook(() => useMessages(source, false), { client: testClient() });
    await waitFor(() => expect(r.result.isSuccess || r.result.isError).toBe(true));
    return r;
  }
  const found = (over: Partial<MessageRow> = {}) => opened(1, { total: 1, held_first: 0, held_count: 1, ranges: [{ first: 0, rows: [viewRow(1, over)] }] });
  const looked = () => (posted()[0]![1] as { list: MailList }).list;

  it("is the core's view, in every account by default, its rows marked by no day, as its order is its own", async () => {
    api.post.mockResolvedValue(found({ date: 1_793_491_200 }));
    const r = await searching({ kind: "search", q: "from:bo", account: A });
    expect(posted()[0]).toEqual(asking({ kind: "search", q: "from:bo", lane: false }));
    expect(r.result.rows[0]).toMatchObject({ id: "1:10:INBOX", ts: null, at: 0 });
    expect(r.result.held).toMatchObject({ view: 1, total: 1 });
    expect(asked()).toEqual([]);
  });
  it("asks for a lane's list as one, which leaves out the Trash and Junk, and a search of the same words as none", async () => {
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "is:receipt", account: A, lane: "papertrail" });
    expect(looked()).toEqual({ kind: "search", q: "is:receipt", lane: true });
    api.post.mockClear();
    await searching({ kind: "search", q: "is:receipt", account: A });
    expect(looked()).toEqual({ kind: "search", q: "is:receipt", lane: false });
  });
  it("looks only in the account you're on when that is what you chose", async () => {
    api.scope = "account";
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "bills", account: A });
    expect(looked()).toEqual({ kind: "search", q: "bills", account: A, lane: false });
  });
  it("looks everywhere with no account in mind, whatever was chosen", async () => {
    api.scope = "account";
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "bills", account: "" });
    expect(looked()).toEqual({ kind: "search", q: "bills", lane: false });
  });
  it("is held to one conversation in its own account", async () => {
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "x", account: A, thread: "t 1" });
    expect(looked()).toEqual({ kind: "search", q: "x", account: A, thread: "t 1", lane: false });
  });
  it("that the index can't read shows the server's words where its results would be", async () => {
    api.post.mockRejectedValue(new ApiError(400, { detail: "Unbalanced quote in the search" }));
    const r = await searching({ kind: "search", q: '"bills', account: A });
    expect(r.result).toMatchObject({ rows: [], error: "Unbalanced quote in the search" });
  });
  it("that the server failed on is a failure, not an empty list", async () => {
    api.post.mockRejectedValue(new ApiError(502, {}));
    const r = await searching({ kind: "search", q: "bills", account: A });
    expect(r.result.isError).toBe(true);
  });
});

describe("the brief's lists", () => {
  async function brief(source: ListSource) {
    api.post.mockResolvedValue(opened(1, { total: 2, held_first: 0, held_count: 2, ranges: [{ first: 0, rows: [
      viewRow(2, { needs_you: true, summary: "Wants an answer.", action: "Reply today", date: 1_793_491_200 }), viewRow(1, { needs_you: true }),
    ] }] }));
    const { useMessages } = await load();
    const r = await renderHook(() => useMessages(source, false), { client: testClient() });
    await waitFor(() => expect(r.result.isSuccess).toBe(true));
    return r.result;
  }

  it("Needs you is the core's view of it, its rows marked by no day, as its order is its own", async () => {
    const list = await brief({ kind: "digest", list: "needs" });
    expect(posted()[0]).toEqual(asking({ kind: "needs_you" }));
    expect(list.rows.map((row) => row.key)).toEqual([2, 1]);
    expect(list.rows[0]).toMatchObject({ summary: "Wants an answer.", action: "Reply today", needsYou: true, ts: null, at: 0 });
    expect(asked()).toEqual([]);
  });
  it("Safe to file is too", async () => {
    await brief({ kind: "digest", list: "tidy" });
    expect(posted()[0]).toEqual(asking({ kind: "safe_to_file" }));
  });
  it("a topic names its label, which the server reads from the brief as it is kept, asking the AI nothing", async () => {
    await brief({ kind: "digest", list: "topic", label: "Travel" });
    expect(posted()[0]).toEqual(asking({ kind: "topic", label: "Travel" }));
    expect(asked()).toEqual([]);
  });
});

it("gives each account its folders, and none for one not read yet", async () => {
  const { useEveryAccountsFolders } = await load();
  const B = "bo@example.test";
  api.get.mockImplementation(async (path: string) => {
    if (path.includes(encodeURIComponent(B))) return new Promise(() => {});
    return { folders: [{ name: "INBOX", role: "inbox" }] };
  });
  const r = await renderHook(() => useEveryAccountsFolders([A, B]), { client: testClient() });
  await waitFor(() => expect(r.result.get(A)).toHaveLength(1));
  expect(r.result.get(B)).toEqual([]);
});
