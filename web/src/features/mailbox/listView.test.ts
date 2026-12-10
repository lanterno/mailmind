import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../lib/api/client";
import type { MessageRow, Moved, RowRange, ViewBatch } from "../../lib/core";
import type { Held, HeldList } from "./listView";

const api = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock("../../lib/api/client", async (real) => ({ ...(await real<typeof import("../../lib/api/client")>()), post: api.post }));

const A = "ada@example.test";
const INBOX: HeldList = { list: "folder", account: A, folder: "INBOX", grouped: false };
// The row at place `at`, as the core's contract says one.
const row = (at: number): MessageRow => ({
  key: at + 1, account: A, folder: "INBOX", uid: at + 1, sender: "Bo", sender_address: "bo@example.test", sent_to: [], sent_to_more: 0,
  subject: `s${at}`, snippet: "", date: 0, when: "", unread: false, flagged: false, attachment: false, junk: false, thread: "",
  count: 1, thread_count: 1, needs_you: false, reply_worthy: false, action: "", summary: "", bucket: null,
});
const rows = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => row(from + i));
// A batch that sends rows `from` to `to` and holds `held`.
const batch = (from: number, to: number, held: [number, number], total = 1000): ViewBatch =>
  ({ total, held_first: held[0], held_count: held[1] - held[0], ranges: from < to ? [{ first: from, rows: rows(from, to) }] : [] });
const opened = (view: number, b: ReturnType<typeof batch> | null, more: object = {}) => ({ ok: true, view, total: b?.total ?? 1000, batch: b, ...more });
const posted = () => api.post.mock.calls.map(([path, body]) => [path as string, body as object]);
const places = (h: Held) => h.rows.map((r) => r.at);
const range = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => from + i);

async function load() {
  vi.resetModules();
  return import("./listView");
}

beforeEach(() => api.post.mockReset());

describe("a list held as the core's view", () => {
  it("opens at the window it shows, each row with its place, and says how its folder's sync went", async () => {
    const { openHeld } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 100, [0, 100]), { syncing: true }));
    const held = await openHeld(INBOX, null, { first: 0, count: 20 });
    expect(posted()).toEqual([["/api/view/open", { ...INBOX, first: 0, count: 20 }]]);
    expect(places(held)).toEqual(range(0, 100));
    expect(held.rows[3]).toMatchObject({ key: 4, subject: "s3", at: 3 });
    expect(held).toMatchObject({ view: 1, first: 0, count: 100, asked: { first: 0, count: 20 }, total: 1000, counts: null, syncing: true, syncFailed: false });
  });

  it("opens an Inbox tab as a view of its own, holding the copy open in the reader where it stands, and counts every tab", async () => {
    const { openHeld } = await load();
    const counts = { everything: 40, needs_you: 3, unread: 12 };
    api.post.mockResolvedValueOnce(opened(1, batch(0, 3, [0, 3], 3), { counts }));
    const kept = { key: 9, folder: "INBOX", uid: 90 };
    const held = await openHeld({ ...INBOX, only: "needs_you" }, { ...kept, subject: "more than a copy" } as typeof kept, { first: 0, count: 20 });
    expect(posted()).toEqual([["/api/view/open", { ...INBOX, only: "needs_you", keep: kept, first: 0, count: 20 }]]);
    expect(held.counts).toEqual(counts);
  });

  it("keeps no copy where there is no tab: every row is held", async () => {
    const { openHeld } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 3, [0, 3], 3)));
    await openHeld(INBOX, { key: 9, folder: "INBOX", uid: 90 }, { first: 0, count: 20 });
    expect(posted()[0]![1]).not.toHaveProperty("keep");
  });

  it("holds an empty list as no rows", async () => {
    const { openHeld } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 0, [0, 0], 0)));
    expect(await openHeld(INBOX, null, { first: 0, count: 20 })).toMatchObject({ rows: [], total: 0 });
  });
});

describe("a window taken", () => {
  async function opening(held: [number, number]) {
    const listView = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(held[0], held[1], held)));
    return { ...listView, held: await listView.openHeld(INBOX, null, { first: held[0], count: 20 }) };
  }

  it("keeps only the rows the view says to hold, and adds the ones it sends", async () => {
    const { taken, held } = await opening([0, 150]);
    const next = taken(held, batch(150, 250, [50, 250]), { first: 150, count: 20 })!;
    expect(places(next)).toEqual(range(50, 250));
    expect(next).toMatchObject({ first: 50, count: 200, asked: { first: 150, count: 20 } });
  });

  it("keeps what it holds where the view sends nothing new", async () => {
    const { taken, held } = await opening([0, 150]);
    const next = taken(held, null, { first: 10, count: 20 })!;
    expect(places(next)).toEqual(range(0, 150));
    expect(next.asked).toEqual({ first: 10, count: 20 });
  });

  it("keeps rows the page took off its list off, as the view still counts them held", async () => {
    const { taken, held } = await opening([0, 150]);
    const filed = { ...held, rows: held.rows.filter((r) => r.at !== 120) };
    expect(places(taken(filed, batch(150, 250, [50, 250]), { first: 150, count: 20 })!)).toEqual(range(50, 250).filter((at) => at !== 120));
  });

  it("says the page and the view no longer line up where it would lack a row the view thinks it sent", async () => {
    const { taken, held } = await opening([0, 150]);
    expect(taken(held, batch(200, 250, [50, 250]), { first: 150, count: 20 })).toBeNull();     // 150 to 200 never came
  });

  it("takes the list's total as the view says it now", async () => {
    const { taken, held } = await opening([0, 150]);
    expect(taken(held, batch(150, 160, [50, 160], 160), { first: 140, count: 20 })!.total).toBe(160);
  });
});

describe("a change its view heard, taken", () => {
  async function opening(held: [number, number]) {
    const listView = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(held[0], held[1], held)));
    return { ...listView, held: await listView.openHeld(INBOX, null, { first: held[0], count: 20 }) };
  }
  // What a view sends once it heard its list change: the runs of rows the page holds that moved, the rows sent, the range held.
  const change = (moved: Moved[], ranges: RowRange[], held: [number, number], total = 1000): ViewBatch =>
    ({ total, held_first: held[0], held_count: held[1] - held[0], ranges, moved });
  const arrived: MessageRow = { ...row(0), key: 5000, subject: "new" };

  it("carries the rows the list still holds as they were to their new places, takes the rows sent and lets go of the rest", async () => {
    const { taken, held } = await opening([0, 100]);
    const next = taken(held, change([{ from: 0, to: 1, count: 99 }], [{ first: 0, rows: [arrived] }], [0, 100], 1001), held.asked)!;
    expect(places(next)).toEqual(range(0, 100));
    expect(next.rows.map((r) => r.key).slice(0, 3)).toEqual([5000, 1, 2]);    // the rows held moved down one
    expect(next.rows.some((r) => r.subject === "s99")).toBe(false);            // and the last let go
    expect(next).toMatchObject({ total: 1001, first: 0, count: 100, asked: held.asked });
  });

  it("lets go of a row the list no longer holds, and moves the rows after it up", async () => {
    const { taken, held } = await opening([0, 100]);
    const next = taken(held, change([{ from: 0, to: 0, count: 10 }, { from: 11, to: 10, count: 89 }], [{ first: 99, rows: [row(100)] }], [0, 100], 999), held.asked)!;
    expect(next.rows.map((r) => r.subject)).toEqual([...range(0, 10), ...range(11, 101)].map((at) => `s${at}`));
    expect(places(next)).toEqual(range(0, 100));
  });

  it("keeps a row the page took off its list off, wherever the view moves its place", async () => {
    const { taken, held } = await opening([0, 100]);
    const filed = { ...held, rows: held.rows.filter((r) => r.at !== 5) };
    const next = taken(filed, change([{ from: 0, to: 1, count: 99 }], [{ first: 0, rows: [arrived] }], [0, 100], 1001), held.asked)!;
    expect(places(next)).toEqual(range(0, 100).filter((at) => at !== 6));
    expect(next.rows.some((r) => r.subject === "s5")).toBe(false);
  });

  it("says the page and the view no longer line up where a change moves rows the page never held", async () => {
    const { taken, held } = await opening([0, 100]);
    expect(taken(held, change([{ from: 50, to: 50, count: 100 }], [], [50, 150]), held.asked)).toBeNull();
  });

  it("says so too where a change would leave the page lacking a row it is to hold", async () => {
    const { taken, held } = await opening([0, 100]);
    expect(taken(held, change([{ from: 0, to: 1, count: 99 }], [], [0, 100], 1001), held.asked)).toBeNull();   // the new row 0 never came
  });

  it("asks the view to hear the change and answers what moved and how many each tab holds, or that the view is gone", async () => {
    const { changesOf, GONE } = await load();
    const counts = { everything: 3, needs_you: 1, unread: 2 };
    const moved = change([{ from: 0, to: 1, count: 2 }], [], [0, 3], 3);
    api.post
      .mockResolvedValueOnce({ ok: true, batch: moved, counts })
      .mockResolvedValueOnce({ ok: true, batch: null })
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }));
    expect(await changesOf(1)).toEqual({ batch: moved, counts });
    expect(await changesOf(1)).toEqual({ batch: null, counts: null });
    expect(await changesOf(1)).toBe(GONE);
    expect(posted()).toEqual([["/api/view/changed", { view: 1 }], ["/api/view/changed", { view: 1 }], ["/api/view/changed", { view: 1 }]]);
  });

  it("tells the view the copy open in the reader, as a tab holds it where it stands", async () => {
    const { changesOf } = await load();
    api.post.mockResolvedValue({ ok: true, batch: null });
    await changesOf(1, { key: 7, folder: "INBOX", uid: 70 });
    expect(posted()).toEqual([["/api/view/changed", { view: 1, keep: { key: 7, folder: "INBOX", uid: 70 } }]]);
  });
});

describe("asking a view for a window", () => {
  it("answers with the batch the view sends, or none where the page lacks nothing", async () => {
    const { windowOf } = await load();
    api.post.mockResolvedValueOnce({ ok: true, batch: batch(150, 250, [50, 250]) }).mockResolvedValueOnce({ ok: true, batch: null });
    expect(await windowOf(1, 150, 20)).toMatchObject({ held_first: 50, held_count: 200 });
    expect(await windowOf(1, 160, 20)).toBeNull();
    expect(posted()).toEqual([["/api/view/visible", { view: 1, first: 150, count: 20 }], ["/api/view/visible", { view: 1, first: 160, count: 20 }]]);
  });

  it("says the view is gone where the server let it go or the list changed, or the answer never came", async () => {
    const { windowOf, GONE } = await load();
    api.post
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockRejectedValueOnce(new ApiError(500, {}));
    for (let i = 0; i < 3; i++) expect(await windowOf(1, 0, 20)).toBe(GONE);
  });

  it("passes on a refusal of what it asked", async () => {
    const { windowOf } = await load();
    api.post.mockRejectedValueOnce(new ApiError(400, {}));
    await expect(windowOf(1, 0, 20)).rejects.toMatchObject({ status: 400 });
  });
});

describe("the views a page holds", () => {
  it("lets a list's view go once it is opened again", async () => {
    const { openHeld } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 10, [0, 10]))).mockResolvedValueOnce(opened(2, batch(0, 10, [0, 10]))).mockResolvedValue({ ok: true });
    await openHeld(INBOX, null, { first: 0, count: 20 });
    await openHeld(INBOX, null, { first: 0, count: 20 });
    expect(posted().slice(2)).toEqual([["/api/view/close", { view: 1 }]]);
  });

  it("lets an open no longer wanted as it answers go itself, and keeps the view the page shows open", async () => {
    const { openHeld } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 10, [0, 10]))).mockResolvedValueOnce(opened(2, batch(0, 10, [0, 10]))).mockResolvedValue({ ok: true });
    await openHeld(INBOX, null, { first: 0, count: 20 });
    await openHeld(INBOX, null, { first: 0, count: 20 }, () => false);
    expect(posted().slice(2)).toEqual([["/api/view/close", { view: 2 }]]);
  });

  it("closes a view let go only once the window asked of it is in", async () => {
    const { openHeld, windowOf } = await load();
    let answer: (v: object) => void = () => undefined;
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 10, [0, 10])))
      .mockImplementationOnce(() => new Promise((done) => { answer = done; }))
      .mockResolvedValueOnce(opened(2, batch(0, 10, [0, 10])))
      .mockResolvedValue({ ok: true });
    await openHeld(INBOX, null, { first: 0, count: 20 });
    const shown = windowOf(1, 5, 20);
    await openHeld(INBOX, null, { first: 0, count: 20 });
    expect(posted().map(([path]) => path)).not.toContain("/api/view/close");
    answer({ ok: true, batch: null });
    expect(await shown).toBeNull();
    expect(posted().slice(3)).toEqual([["/api/view/close", { view: 1 }]]);
  });

  it("holds one for each list and tab, and lets the oldest go past eight", async () => {
    const { openHeld } = await load();
    let view = 0;
    api.post.mockImplementation(async (path: string) => (path === "/api/view/open" ? opened(++view, batch(0, 10, [0, 10], 10)) : { ok: true }));
    for (let n = 0; n < 8; n++) await openHeld({ list: "folder", account: A, folder: `F${n}`, grouped: false }, null, { first: 0, count: 20 });
    await openHeld({ list: "inboxes", grouped: true, only: "unread" }, null, { first: 0, count: 20 });
    await openHeld({ list: "inboxes", grouped: true, only: "needs_you" }, null, { first: 0, count: 20 });
    const closed = posted().filter(([path]) => path === "/api/view/close").map(([, body]) => body);
    expect(closed).toEqual([{ view: 1 }, { view: 2 }]);
  });
});
