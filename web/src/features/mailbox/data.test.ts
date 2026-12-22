import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListSource } from "../../app/route";
import { ApiError } from "../../lib/api/client";
import type { ViewTab } from "../../lib/api/types";
import type { Copy } from "../../lib/copy";
import type { MessageRow } from "../../lib/core";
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
  count: 1, thread_count: 1, needs_you: false, reply_worthy: false, action: "", summary: "", bucket: null, ...over,
});
// A view's batch: the rows from `first` it sends, and what it holds.
const batch = (first: number, keys: number[], held: [number, number], total: number) =>
  ({ total, held_first: held[0], held_count: held[1], ranges: [{ first, rows: keys.map((k) => viewRow(k)) }] });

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
  type Props = { source: ListSource | null; only?: ViewTab | null; kept?: Copy | null };
  async function listing(source: ListSource | null, grouped = false, only: ViewTab | null = null, kept: Copy | null = null) {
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
    api.post.mockResolvedValue({ ok: true, view: 1, total: 2, syncing: true, batch: batch(0, [1, 2], [0, 2], 2) });
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "Lists" }, true);
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "folder", account: A, folder: "Lists", grouped: true, first: 0, count: 50 }]]);
    expect(asked()).toEqual([]);
    expect(r.result.rows.map((row) => [row.id, row.at])).toEqual([["1:10:INBOX", 0], ["2:20:INBOX", 1]]);
    expect(r.result).toMatchObject({ syncing: true, syncFailed: false, catchingUp: false });
    expect(r.result.held).toMatchObject({ view: 1, total: 2 });
  });
  it("opens an Inbox tab as a view of its own, which holds the copy open in the reader where it stands", async () => {
    const counts = { everything: 9, needs_you: 1, unread: 4 };
    api.post.mockResolvedValue({ ok: true, view: 1, total: 1, counts, batch: batch(0, [1], [0, 1], 1) });
    const kept = { key: 7, folder: "INBOX", uid: 70 };
    const { r, settled } = await listing(inbox, false, "needs_you", kept);
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, only: "needs_you", keep: kept, first: 0, count: 50 }]]);
    expect(r.result.held!.counts).toEqual(counts);
  });
  it("opens nothing again as another copy opens: the tab keeps the one it held until it is read again", async () => {
    api.post.mockResolvedValue({ ok: true, view: 1, total: 1, batch: batch(0, [1], [0, 1], 1) });
    const { r, settled } = await listing(inbox, false, "unread", { key: 1, folder: "INBOX", uid: 10 });
    await settled();
    await r.rerender({ source: inbox, only: "unread", kept: { key: 2, folder: "INBOX", uid: 20 } });
    expect(posted()).toHaveLength(1);
  });
  it("shows another tab's rows of the same list until its own come, but never another list's", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
      .mockImplementation(() => new Promise((done) => { answer = done; }));
    const { r, settled } = await listing(inbox, false, "everything");
    await settled();
    await r.rerender({ source: inbox, only: "unread", kept: null });
    expect(keys(r.result.rows)).toEqual([1, 2]);
    await act(async () => answer({ ok: true, view: 2, total: 1, batch: batch(0, [2], [0, 1], 1) }));
    await waitFor(() => expect(keys(r.result.rows)).toEqual([2]));
    await r.rerender({ source: { kind: "folder", account: A, folder: "Lists" }, only: null, kept: null });
    expect(r.result.rows).toEqual([]);
  });
  it("says what it shows as it scrolls: the view sends the rows it lacks, and the page lets go of the rest", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValueOnce({ ok: true, batch: from(150, 150, [150, 150], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(200, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(150));
    expect(posted()[1]).toEqual(["/api/view/visible", { view: 1, first: 200, count: 20 }]);
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(150, 150));
  });
  it("asks one window at a time, and of those asked meanwhile only the last", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValueOnce({ ok: true, batch: from(200, 150, [200, 150], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => {
      r.result.show(60, 20);
      r.result.show(150, 20);
      r.result.show(250, 20);
    });
    expect(posted()).toHaveLength(2);
    await act(async () => answer({ ok: true, batch: from(100, 50, [0, 150], 1000) }));
    await waitFor(() => expect(r.result.held!.first).toBe(200));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, first: 60, count: 20 }, { view: 1, first: 250, count: 20 }]);
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(200, 150));
  });
  it("gives the row at a place the page doesn't hold once the window from it is in, after any window asked before it", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValueOnce({ ok: true, batch: from(450, 100, [450, 100], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    let found: { at?: number } | undefined;
    await act(async () => {
      r.result.show(300, 20);
      void r.result.rowAt(500).then((row) => { found = row; });
    });
    expect(found).toBeUndefined();
    await act(async () => answer({ ok: true, batch: from(250, 100, [250, 100], 1000) }));
    await waitFor(() => expect(found?.at).toBe(500));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, first: 300, count: 20 }, { view: 1, first: 500, count: 1 }]);
  });
  it("gives the row a move asked for though the list said it shows another window while it was on its way", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(900, 100, [900, 100], 1000) })
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValue({ ok: true, batch: from(900, 100, [900, 100], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    let found: { at?: number } | undefined;
    await act(async () => {
      void r.result.rowAt(1).then((row) => { found = row; });
      r.result.show(950, 20);              // the list, still scrolled to its end
    });
    await act(async () => answer({ ok: true, batch: from(0, 100, [0, 100], 1000) }));
    await waitFor(() => expect(found?.at).toBe(1));
    await waitFor(() => expect(r.result.held!.first).toBe(0));
    expect(posted().slice(1).map(([, body]) => body)).toEqual([{ view: 1, first: 1, count: 1 }]);
    await act(async () => r.result.show(950, 20));     // once it is in, the list says what it shows again
    await waitFor(() => expect(r.result.held!.first).toBe(900));
  });
  it("asks nothing for the window it was last served", async () => {
    api.post.mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(0, 50));
    expect(posted()).toHaveLength(1);
  });
  it("opens the list again at the window shown where its view is gone, and says nothing of the sync then", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, syncing: true, batch: from(0, 100, [0, 100], 1000) })
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockResolvedValueOnce({ ok: true, view: 2, total: 990, syncing: true, batch: from(400, 150, [400, 150], 990) })
      .mockResolvedValue({ ok: true });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(500, 20));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(posted()[2]).toEqual(["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, first: 500, count: 20 }]);
    expect(r.result).toMatchObject({ syncing: false, held: { total: 990, first: 400 } });
  });
  it("opens the list again where a batch would leave the page lacking rows the view thinks it has", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValueOnce({ ok: true, batch: from(200, 100, [150, 150], 1000) })      // 150 to 200 never came
      .mockResolvedValueOnce({ ok: true, view: 2, total: 1000, batch: from(150, 150, [150, 150], 1000) })
      .mockResolvedValue({ ok: true });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(200, 20));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(150, 150));
  });
  it("keeps a row filed while its window was on its way off the rows the batch leaves", async () => {
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }));
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(100, 20));
    const { editList } = await import("./listData");
    await act(async () => {
      for (const query of client.getQueryCache().findAll({ queryKey: ["messages"] })) {
        client.setQueryData(query.queryKey, (d: Parameters<typeof editList>[0] | undefined) => d && editList(d, (rows) => rows.filter((row) => row.at !== 60)));
      }
    });
    await act(async () => answer({ ok: true, batch: from(100, 100, [50, 150], 1000) }));
    await waitFor(() => expect(r.result.held!.first).toBe(50));
    expect(r.result.rows.map((row) => row.at)).not.toContain(60);
    expect(r.result.rows).toHaveLength(149);
  });
  it("opens again, as the event stream asks it to read the list again, at the window it shows", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValueOnce({ ok: true, batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce({ ok: true, view: 2, total: 1001, batch: from(300, 150, [300, 150], 1001) })
      .mockResolvedValue({ ok: true });
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await act(async () => client.invalidateQueries({ queryKey: ["messages"] }));
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    expect(posted()[2]).toEqual(["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, first: 350, count: 20 }]);
  });
  it("keeps open the view of the read asked last, though one asked before it answers after it", async () => {
    let first: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockImplementationOnce(() => new Promise((done) => { first = done; }))
      .mockResolvedValueOnce({ ok: true, view: 3, total: 999, batch: from(0, 100, [0, 100], 999) })
      .mockResolvedValue({ ok: true, batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => {
      void client.invalidateQueries({ queryKey: ["messages"] });      // as the server answers a filing
      void client.invalidateQueries({ queryKey: ["messages"] });      // and as its event says the list changed
    });
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    await act(async () => first({ ok: true, view: 2, total: 999, batch: from(0, 100, [0, 100], 999) }));
    const closed = () => posted().filter(([path]) => path === "/api/view/close").map(([, body]) => body);
    await waitFor(() => expect(closed()).toEqual([{ view: 1 }, { view: 2 }]));
    expect(r.result.held!.view).toBe(3);
    await act(async () => r.result.show(10, 20));
    expect(posted().at(-1)).toEqual(["/api/view/visible", { view: 3, first: 10, count: 20 }]);
  });
  it("lets the open it made where its view was gone go, where the list was read again meanwhile", async () => {
    let reopened: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockImplementationOnce(() => new Promise((done) => { reopened = done; }))
      .mockResolvedValueOnce({ ok: true, view: 3, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValue({ ok: true, batch: null });
    const { r, client, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(10, 20));
    await waitFor(() => expect(posted()).toHaveLength(3));
    await act(async () => client.invalidateQueries({ queryKey: ["messages"] }));
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    await act(async () => reopened({ ok: true, view: 2, total: 1000, batch: from(0, 100, [0, 100], 1000) }));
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
        .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
        .mockResolvedValueOnce({ ok: true, batch: landed([0, 100], 1001) });
      const { r, client, settled } = await listing(inbox);
      await settled();
      const listsChanged = await heard();
      await act(async () => listsChanged(client));
      await waitFor(() => expect(r.result.held!.total).toBe(1001));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/changed"]);
      expect(posted()[1]).toEqual(["/api/view/changed", { view: 1 }]);
      expect(keys(r.result.rows).slice(0, 3)).toEqual([5000, 1, 2]);
      expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(0, 100));
      expect(r.result.held!.view).toBe(1);
    });
    it("opens a list whose folder couldn't be read again for a person's own change, and never for the stream's word", async () => {
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 0, sync_failed: true })
        .mockResolvedValueOnce({ ok: true, batch: null })
        .mockResolvedValue({ ok: true, view: 2, total: 1000, batch: from(0, 100, [0, 100], 1000) });
      const { r, client, settled } = await listing(inbox);
      await settled();
      expect(r.result.syncFailed).toBe(true);
      const listsChanged = await heard();
      await act(async () => listsChanged(client));
      await waitFor(() => expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/changed"]));
      expect(r.result.syncFailed).toBe(true);
      await act(async () => listsChanged(client, undefined, true));
      await waitFor(() => expect(r.result.held!.total).toBe(1000));
      expect(r.result.syncFailed).toBe(false);
    });
    it("takes how many each of its tabs holds now", async () => {
      const counts = { everything: 1000, needs_you: 4, unread: 9 };
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, counts, batch: from(0, 100, [0, 100], 1000) })
        .mockResolvedValueOnce({ ok: true, batch: null, counts: { ...counts, unread: 8 } });
      const { r, client, settled } = await listing(inbox, false, "everything");
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(r.result.held!.counts!.unread).toBe(8));
      expect(r.result.rows).toHaveLength(100);
    });
    it("tells a tab's view the copy open in the reader now, though another was open as the tab opened", async () => {
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
        .mockResolvedValue({ ok: true, batch: null });
      const { r, client, settled } = await listing(inbox, false, "unread");
      await settled();
      const now = { key: 2, folder: "INBOX", uid: 20 };
      await r.rerender({ source: inbox, only: "unread", kept: now });          // the reader opens a copy: nothing opens again
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(2));
      expect(posted()[1]).toEqual(["/api/view/changed", { view: 1, keep: now }]);
      await r.rerender({ source: inbox, only: "unread", kept: null });         // and closes: the tab holds nothing more
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(3));
      expect(posted()[2]).toEqual(["/api/view/changed", { view: 1 }]);
    });
    it("tells a list that isn't a tab no copy to hold", async () => {
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
        .mockResolvedValue({ ok: true, batch: null });
      const { client, settled } = await listing(inbox, false, null, { key: 2, folder: "INBOX", uid: 20 });
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(posted()).toHaveLength(2));
      expect(posted()[1]).toEqual(["/api/view/changed", { view: 1 }]);
    });
    it("hears it after the window on its way, each taken on the rows the one before left", async () => {
      let answer: (v: object) => void = () => undefined;
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
        .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
        .mockResolvedValueOnce({ ok: true, batch: landed([0, 150], 1001) });
      const { r, client, settled } = await listing(inbox);
      await settled();
      await act(async () => r.result.show(60, 20));
      await act(async () => (await heard())(client));
      expect(posted()).toHaveLength(2);                                     // the change waits for the window
      await act(async () => answer({ ok: true, batch: from(100, 50, [0, 150], 1000) }));
      await waitFor(() => expect(r.result.held!.total).toBe(1001));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/visible", "/api/view/changed"]);
      expect(r.result.rows.map((row) => row.at)).toEqual(placesFrom(0, 150));
      expect(keys(r.result.rows).slice(0, 2)).toEqual([5000, 1]);
    });
    it("opens the list again at the window it shows where its view is gone", async () => {
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
        .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
        .mockResolvedValueOnce({ ok: true, view: 2, total: 1001, batch: from(0, 100, [0, 100], 1001) })
        .mockResolvedValue({ ok: true });
      const { r, client, settled } = await listing(inbox);
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(r.result.held!.view).toBe(2));
      expect(posted()[2]).toEqual(["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, first: 0, count: 50 }]);
    });
    it("opens again, rather than hear it, while its folder is still being read: opened again, it says how that went", async () => {
      api.post
        .mockResolvedValueOnce({ ok: true, view: 1, total: 0, syncing: true, batch: batch(0, [], [0, 0], 0) })
        .mockResolvedValueOnce({ ok: true, view: 2, total: 100, batch: from(0, 100, [0, 100], 100) })
        .mockResolvedValue({ ok: true });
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
        .mockResolvedValueOnce({ ok: true, view: 1, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
        .mockResolvedValueOnce({ ok: true, batch: { ...landed([0, 3], 3), ranges: [{ first: 0, rows: [arrived] }], moved: [{ from: 0, to: 1, count: 2 }] } });
      const { r, client, settled } = await listing({ kind: "folder", account: A, folder: "__snoozed__" });
      await settled();
      await act(async () => (await heard())(client));
      await waitFor(() => expect(keys(r.result.rows)).toEqual([5000, 1, 2]));
      expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/changed"]);
      expect(api.get).not.toHaveBeenCalled();
    });
  });
  it("opens at its top again, come back to from another list, rather than where it was scrolled", async () => {
    const lists: ListSource = { kind: "folder", account: A, folder: "Lists" };
    let opened: (answer: unknown) => void = () => undefined;
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValueOnce({ ok: true, batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce({ ok: true, view: 2, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
      .mockImplementationOnce(() => new Promise((done) => { opened = done; }))
      .mockResolvedValue({ ok: true });
    const { r, settled } = await listing(inbox);
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await r.rerender({ source: lists, only: null, kept: null });
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    await r.rerender({ source: inbox, only: null, kept: null });
    expect(r.result.rows).toEqual([]);          // nothing of where it was scrolled shows first
    await act(async () => opened({ ok: true, view: 3, total: 1000, batch: from(0, 100, [0, 100], 1000) }));
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    expect(posted()[3]).toEqual(["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, first: 0, count: 50 }]);
    expect(r.result.rows[0]!.at).toBe(0);
  });
  it("keeps where it was scrolled as it goes to another of its tabs and back", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 1000, batch: from(0, 100, [0, 100], 1000) })
      .mockResolvedValueOnce({ ok: true, batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValueOnce({ ok: true, view: 2, total: 2, batch: batch(0, [1, 2], [0, 2], 2) })
      .mockResolvedValueOnce({ ok: true, view: 3, total: 1000, batch: from(300, 150, [300, 150], 1000) })
      .mockResolvedValue({ ok: true });
    const { r, settled } = await listing(inbox, false, "everything");
    await settled();
    await act(async () => r.result.show(350, 20));
    await waitFor(() => expect(r.result.held!.first).toBe(300));
    await r.rerender({ source: inbox, only: "unread", kept: null });
    await waitFor(() => expect(r.result.held!.view).toBe(2));
    await r.rerender({ source: inbox, only: "everything", kept: null });
    expect(r.result.held!.first).toBe(300);
    await waitFor(() => expect(r.result.held!.view).toBe(3));
    expect(posted()[3]).toEqual(["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: false, only: "everything", first: 350, count: 20 }]);
  });
  it("opens a view that isn't a folder as the core's view, of one account", async () => {
    api.post.mockResolvedValue({ ok: true, view: 1, total: 1, batch: batch(0, [1], [0, 1], 1) });
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "__muted__" });
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "muted", account: A, grouped: false, first: 0, count: 50 }]]);
    expect(asked()).toEqual([]);
    expect(r.result).toMatchObject({ held: { view: 1, total: 1 } });
    expect(r.result.rows[0]).toMatchObject({ key: 1, at: 0 });
  });
  it("opens one over every account with no account named, and shows more as it scrolls rather than a page at a time", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 300, batch: from(0, 100, [0, 100], 300) })
      .mockResolvedValueOnce({ ok: true, batch: from(100, 100, [0, 200], 300) });
    const { r, settled } = await listing({ kind: "across", folder: "__snoozed__" });
    await settled();
    expect(posted()[0]).toEqual(["/api/view/open", { list: "snoozed", grouped: false, first: 0, count: 50 }]);
    await act(async () => r.result.show(80, 20));
    await waitFor(() => expect(r.result.rows).toHaveLength(200));
    expect(posted()[1]).toEqual(["/api/view/visible", { view: 1, first: 80, count: 20 }]);
  });
  it("opens every Inbox as one view for All inboxes", async () => {
    api.post.mockResolvedValue({ ok: true, view: 1, total: 1, syncing: true, batch: batch(0, [1], [0, 1], 1) });
    const { r, settled } = await listing({ kind: "allInboxes" }, false, "unread");
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "inboxes", grouped: false, only: "unread", first: 0, count: 50 }]]);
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
  const found = (over: Partial<MessageRow> = {}) => ({ ok: true, view: 1, total: 1, batch: { total: 1, held_first: 0, held_count: 1, ranges: [{ first: 0, rows: [viewRow(1, over)] }] } });
  const opening = () => posted()[0]![1];

  it("is the core's view, in every account by default, its rows marked by no day, as its order is its own", async () => {
    api.post.mockResolvedValue(found({ date: 1_793_491_200 }));
    const r = await searching({ kind: "search", q: "from:bo", account: A });
    expect(posted()[0]).toEqual(["/api/view/open", { list: "search", q: "from:bo", account: A, scope: "all", grouped: false, first: 0, count: 50 }]);
    expect(r.result.rows[0]).toMatchObject({ id: "1:10:INBOX", ts: null, at: 0 });
    expect(r.result.held).toMatchObject({ view: 1, total: 1 });
    expect(asked()).toEqual([]);
  });
  it("asks for a lane's list as one, which leaves out the Trash and Junk, and a search of the same words as none", async () => {
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "is:receipt", account: A, lane: "papertrail" });
    expect(opening()).toMatchObject({ q: "is:receipt", lane: "papertrail" });
    api.post.mockClear();
    await searching({ kind: "search", q: "is:receipt", account: A });
    expect(opening()).not.toHaveProperty("lane");
  });
  it("looks only in the account you're on when that is what you chose", async () => {
    api.scope = "account";
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "bills", account: A });
    expect(opening()).toMatchObject({ scope: "account", account: A });
  });
  it("looks everywhere with no account in mind, whatever was chosen", async () => {
    api.scope = "account";
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "bills", account: "" });
    expect(opening()).toMatchObject({ scope: "all" });
  });
  it("is held to one conversation in its own account", async () => {
    api.post.mockResolvedValue(found());
    await searching({ kind: "search", q: "x", account: A, thread: "t 1" });
    expect(opening()).toMatchObject({ scope: "account", account: A, thread: "t 1" });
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
    api.post.mockResolvedValue({ ok: true, view: 1, total: 2, batch: { total: 2, held_first: 0, held_count: 2, ranges: [{ first: 0, rows: [
      viewRow(2, { needs_you: true, summary: "Wants an answer.", action: "Reply today", date: 1_793_491_200 }), viewRow(1, { needs_you: true }),
    ] }] } });
    const { useMessages } = await load();
    const r = await renderHook(() => useMessages(source, false), { client: testClient() });
    await waitFor(() => expect(r.result.isSuccess).toBe(true));
    return r.result;
  }

  it("Needs you is the core's view of it, its rows marked by no day, as its order is its own", async () => {
    const list = await brief({ kind: "digest", list: "needs" });
    expect(posted()[0]).toEqual(["/api/view/open", { list: "brief", brief: "needs_you", grouped: false, first: 0, count: 50 }]);
    expect(list.rows.map((row) => row.key)).toEqual([2, 1]);
    expect(list.rows[0]).toMatchObject({ summary: "Wants an answer.", action: "Reply today", needsYou: true, ts: null, at: 0 });
    expect(asked()).toEqual([]);
  });
  it("Safe to file is too", async () => {
    await brief({ kind: "digest", list: "tidy" });
    expect(posted()[0]![1]).toMatchObject({ list: "brief", brief: "safe_to_file" });
  });
  it("a topic names its label, which the server reads from the brief as it is kept, asking the AI nothing", async () => {
    await brief({ kind: "digest", list: "topic", label: "Travel" });
    expect(posted()[0]![1]).toMatchObject({ list: "brief", brief: "topic", label: "Travel" });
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
