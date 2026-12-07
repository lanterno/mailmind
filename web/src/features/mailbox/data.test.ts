import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListSource } from "../../app/route";
import { ApiError } from "../../lib/api/client";
import type { Copy } from "../../lib/copy";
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
const item = (key: number, over: object = {}) => ({
  key, uid: key * 10, account: A, folder: "INBOX", from_name: "Bo", from_addr: "bo@example.test", subject: `s${key}`, snippet: "", when: "9:00",
  bucket: null, ...over,
});
const page = (keys: number[], over: object = {}) => ({ items: keys.map((k) => item(k)), has_more: false, total: keys.length, ...over });
// A view's batch: the rows from `first` it sends, and what it holds.
const batch = (first: number, keys: number[], held: [number, number], total: number) =>
  ({ total, held_first: held[0], held_count: held[1], ranges: [{ first, rows: keys.map((k) => item(k)) }] });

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
  async function listing(source: ListSource | null, grouped = false) {
    const { useMessages } = await load();
    const client = testClient();
    const r = await renderHook((p: { source: ListSource | null }) => useMessages(p.source, grouped), { props: { source }, client });
    return { r, client, settled: () => waitFor(() => expect(r.result.isSuccess || r.result.isError).toBe(true)) };
  }

  it("opens a folder as the core's view, its first window of 200, as conversations when grouped, and says whether it is still syncing", async () => {
    api.post.mockResolvedValue({ ok: true, view: 1, total: 2, syncing: true, batch: batch(0, [1, 2], [0, 2], 2) });
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "INBOX" }, true);
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "folder", account: A, folder: "INBOX", grouped: true, first: 0, count: 200 }]]);
    expect(asked()).toEqual([]);
    const first = r.result.data!.pages[0]!;
    expect(first.rows.map((row) => row.id)).toEqual(["1:10:INBOX", "2:20:INBOX"]);
    expect(first).toMatchObject({ syncing: true, syncFailed: false, catchingUp: false, hasMore: false, total: 2 });
  });
  it("shows the next window from after the rows it holds, and stops at the list's total", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 5, batch: batch(0, [1, 2, 3], [0, 3], 5) })
      .mockResolvedValueOnce({ ok: true, batch: batch(3, [4, 5], [0, 5], 5) });
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "Lists" });
    await settled();
    expect(r.result.hasNextPage).toBe(true);
    await r.result.fetchNextPage();
    await waitFor(() => expect(r.result.data?.pages).toHaveLength(2));
    expect(posted()[1]).toEqual(["/api/view/visible", { view: 1, first: 3, count: 200 }]);
    expect(r.result.data!.pages[1]!.rows.map((row) => row.key)).toEqual([4, 5]);
    expect(r.result.hasNextPage).toBe(false);
  });
  it("ends the list at a window that brings no rows, whatever its total says", async () => {
    api.post
      .mockResolvedValueOnce({ ok: true, view: 1, total: 5, batch: batch(0, [1, 2, 3], [0, 3], 5) })
      .mockResolvedValueOnce({ ok: true, batch: null })
      .mockResolvedValueOnce({ ok: true, view: 2, total: 5, batch: { total: 5, held_first: 0, held_count: 3, ranges: [] } })
      .mockResolvedValue({ ok: true });
    const { r, settled } = await listing({ kind: "folder", account: A, folder: "Lists" });
    await settled();
    expect(r.result.data?.pages).toHaveLength(1);
    await r.result.fetchNextPage();
    await waitFor(() => expect(r.result.data?.pages).toHaveLength(2));
    expect(r.result.data!.pages[1]!.rows).toEqual([]);
    expect(r.result.hasNextPage).toBe(false);
  });
  it("reads a virtual folder of one account through its route, which reads it whole", async () => {
    api.get.mockResolvedValue(page([1], { muted: true }));
    const { settled } = await listing({ kind: "folder", account: A, folder: "__muted__" });
    await settled();
    expect(asked()).toEqual([`/api/messages?account=${encodeURIComponent(A)}&folder=__muted__&limit=200&offset=0`]);
    expect(posted()).toEqual([]);
  });
  it("reads a virtual folder over every account without naming one", async () => {
    api.get.mockResolvedValue(page([]));
    const { settled } = await listing({ kind: "across", folder: "__snoozed__" });
    await settled();
    expect(asked()).toEqual(["/api/messages?folder=__snoozed__&limit=200&offset=0"]);
  });
  it("opens every Inbox as one view for All inboxes", async () => {
    api.post.mockResolvedValue({ ok: true, view: 1, total: 1, syncing: true, batch: batch(0, [1], [0, 1], 1) });
    const { r, settled } = await listing({ kind: "allInboxes" });
    await settled();
    expect(posted()).toEqual([["/api/view/open", { list: "inboxes", grouped: false, first: 0, count: 200 }]]);
    expect(r.result.data!.pages[0]).toMatchObject({ syncing: true, syncFailed: false });
  });
  it("reads nothing for Documents or the Screener, which list on their own, nor with nowhere to be", async () => {
    for (const source of [{ kind: "documents" }, { kind: "folder", account: A, folder: "__screener__" }, null] as (ListSource | null)[]) {
      const { r } = await listing(source);
      expect(r.result.fetchStatus).toBe("idle");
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

  it("looks in every account by default", async () => {
    api.get.mockResolvedValue({ items: [item(1, { date: "2026-11-01" })], has_more: false, total: 1 });
    const r = await searching({ kind: "search", q: "from:bo", account: A });
    expect(asked()[0]).toBe(`/api/search?q=from%3Abo&scope=all&account=${encodeURIComponent(A)}&limit=200&offset=0`);
    expect(r.result.data!.pages[0]!.rows[0]).toMatchObject({ id: "1:10:INBOX", date: "2026-11-01" });
  });
  it("asks for a lane's list as one, which leaves out the Trash and Junk, and a search of the same words as none", async () => {
    api.get.mockResolvedValue({ items: [], has_more: false, total: 0 });
    await searching({ kind: "search", q: "is:receipt", account: A, lane: "papertrail" });
    expect(asked()[0]).toBe(`/api/search?q=is%3Areceipt&scope=all&account=${encodeURIComponent(A)}&lane=papertrail&limit=200&offset=0`);
    await searching({ kind: "search", q: "is:receipt", account: A });
    expect(asked()[1]).not.toContain("lane=");
  });
  it("looks only in the account you're on when that is what you chose", async () => {
    api.scope = "account";
    api.get.mockResolvedValue({ items: [], has_more: false, total: 0 });
    await searching({ kind: "search", q: "bills", account: A });
    expect(asked()[0]).toContain("scope=account&");
  });
  it("looks everywhere with no account in mind, whatever was chosen", async () => {
    api.scope = "account";
    api.get.mockResolvedValue({ items: [], has_more: false, total: 0 });
    await searching({ kind: "search", q: "bills", account: "" });
    expect(asked()[0]).toContain("scope=all&");
  });
  it("is held to one conversation in its own account", async () => {
    api.get.mockResolvedValue({ items: [], has_more: false, total: 0 });
    await searching({ kind: "search", q: "x", account: A, thread: "t 1" });
    expect(asked()[0]).toContain(`scope=account&account=${encodeURIComponent(A)}&thread=t%201&`);
  });
  it("that the index can't read shows the server's words where its results would be", async () => {
    api.get.mockRejectedValue(new ApiError(400, { detail: "Unbalanced quote in the search" }));
    const r = await searching({ kind: "search", q: '"bills', account: A });
    expect(r.result.data!.pages[0]).toMatchObject({ rows: [], total: 0, hasMore: false, error: "Unbalanced quote in the search" });
  });
  it("that the server failed on is a failure, not an empty list", async () => {
    api.get.mockRejectedValue(new ApiError(502, {}));
    const r = await searching({ kind: "search", q: "bills", account: A });
    expect(r.result.isError).toBe(true);
  });
});

describe("the brief's lists", () => {
  const digest = {
    items: [
      { ...item(1), needs_you: true, importance: 1 }, { ...item(2), needs_you: true, importance: 5 }, { ...item(3), safe_to_file: true }, item(4),
    ],
  };
  const answers = (path: string) => (path === "/api/digest" ? digest : { groups: [{ label: "Travel", messages: [{ key: 4, folder: "INBOX", uid: 40 }, { key: 9, folder: "INBOX", uid: 90 }] }] });

  async function brief(source: ListSource) {
    api.get.mockImplementation(async (path: string) => answers(path));
    const { useMessages } = await load();
    const r = await renderHook(() => useMessages(source, false), { client: testClient() });
    await waitFor(() => expect(r.result.isSuccess).toBe(true));
    return r.result.data!.pages[0]!;
  }

  it("Needs you lists what needs you, the weightiest first", async () => {
    const list = await brief({ kind: "digest", list: "needs" });
    expect(list.rows.map((row) => row.key)).toEqual([2, 1]);
    expect(list).toMatchObject({ total: 2, hasMore: false });
  });
  it("Safe to file lists what is", async () => {
    expect((await brief({ kind: "digest", list: "tidy" })).rows.map((row) => row.key)).toEqual([3]);
  });
  it("a topic lists the brief's mail on it that the digest still holds, and asks the AI nothing", async () => {
    const list = await brief({ kind: "digest", list: "topic", label: "Travel" });
    expect(list.rows.map((row) => row.key)).toEqual([4]);
    expect(asked()).toEqual(["/api/digest", "/api/briefing"]);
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
