import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../lib/api/client";
import type { HeldList } from "./listView";

const api = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock("../../lib/api/client", async (real) => ({ ...(await real<typeof import("../../lib/api/client")>()), post: api.post }));

const A = "ada@example.test";
const INBOX: HeldList = { list: "folder", account: A, folder: "INBOX", grouped: false };
const row = (at: number) => ({ key: at + 1, uid: at + 1, account: A, folder: "INBOX", subject: `s${at}` });
const rows = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => row(from + i));
// A batch that sends rows `from` to `to` and holds `held`.
const batch = (from: number, to: number, held: [number, number], total = 1000) =>
  ({ total, held_first: held[0], held_count: held[1] - held[0], ranges: from < to ? [{ first: from, rows: rows(from, to) }] : [] });
const opened = (view: number, b: ReturnType<typeof batch> | null, more: object = {}) => ({ ok: true, view, total: b?.total ?? 1000, batch: b, ...more });
const posted = () => api.post.mock.calls.map(([path, body]) => [path as string, body as object]);
const keys = (r: { rows: { key: number }[] }) => r.rows.map((x) => x.key);

async function load() {
  vi.resetModules();
  return import("./listView");
}

beforeEach(() => api.post.mockReset());

describe("a list held as the core's view", () => {
  it("opens with its first window, and says how its folder's sync went", async () => {
    const { shown } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250]), { syncing: true }));
    const r = await shown(INBOX, 0, 200);
    expect(posted()).toEqual([["/api/view/open", { ...INBOX, first: 0, count: 200 }]]);
    expect(keys(r)).toEqual(rows(0, 200).map((x) => x.key));
    expect(r).toMatchObject({ total: 1000, syncing: true, syncFailed: false, catchingUp: false });
  });

  it("shows a later window from the rows it already holds and the ones the view sends", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250])))
      .mockResolvedValueOnce({ ok: true, batch: batch(250, 450, [150, 450]) });
    await shown(INBOX, 0, 200);
    const r = await shown(INBOX, 200, 200);
    expect(posted()[1]).toEqual(["/api/view/visible", { view: 1, first: 200, count: 200 }]);
    expect(keys(r)).toEqual(rows(200, 400).map((x) => x.key));
    expect(r).toMatchObject({ total: 1000, syncing: false });
  });

  it("keeps only what the view says to hold, and opens the list again where it no longer holds a window asked for", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250])))
      .mockResolvedValueOnce({ ok: true, batch: batch(250, 450, [150, 450]) })
      .mockResolvedValueOnce({ ok: true, batch: batch(450, 650, [350, 650]) })
      .mockResolvedValueOnce({ ok: true, batch: null })
      .mockResolvedValueOnce(opened(2, batch(350, 650, [350, 650])))
      .mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    await shown(INBOX, 200, 200);
    expect(keys(await shown(INBOX, 400, 200))).toEqual(rows(400, 600).map((x) => x.key));
    // The view says it holds 350 to 650, and sent nothing more: the page lacks 600 to 650, so it opens the list there.
    expect(keys(await shown(INBOX, 600, 200))).toEqual(rows(600, 650).map((x) => x.key));
    expect(posted().map(([path]) => path).slice(3)).toEqual(["/api/view/visible", "/api/view/open", "/api/view/close"]);
  });

  it("asks a window again that failed on its way, and opens the list again when the view thinks the page has it", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250])))
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))       // the view sent 250 to 450, but the page never had them
      .mockResolvedValueOnce({ ok: true, batch: null })              // the same window again: the view thinks it holds them
      .mockResolvedValueOnce(opened(2, batch(150, 450, [150, 450])))
      .mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    await expect(shown(INBOX, 200, 200)).rejects.toThrow("Failed to fetch");
    const r = await shown(INBOX, 200, 200);
    expect(posted().slice(1, 4)).toEqual([
      ["/api/view/visible", { view: 1, first: 200, count: 200 }],
      ["/api/view/visible", { view: 1, first: 200, count: 200 }],
      ["/api/view/open", { ...INBOX, first: 200, count: 200 }],
    ]);
    expect(keys(r)).toEqual(rows(200, 400).map((x) => x.key));
    expect(r.syncing).toBe(false);
  });

  it("opens the list again, at its total now, when a window comes back short of what the view counted as it opened", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250], 350)))
      .mockResolvedValueOnce({ ok: true, batch: batch(250, 330, [150, 350], 350) })   // twenty rows left the list since
      .mockResolvedValueOnce(opened(2, batch(150, 330, [150, 330], 330)))
      .mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    const r = await shown(INBOX, 200, 200);
    expect(posted()[2]).toEqual(["/api/view/open", { ...INBOX, first: 200, count: 200 }]);
    expect(keys(r)).toEqual(rows(200, 330).map((x) => x.key));
    expect(r.total).toBe(330);
  });

  it("opens the list again at the next window when rows were filed off what the page shows, rather than lining it up with the view's places", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250])))
      .mockResolvedValueOnce(opened(2, batch(145, 445, [145, 445], 995)))
      .mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    // Five of the first 200 were archived and taken off the page: its next window starts at 195, at the list's places now.
    const r = await shown(INBOX, 195, 200);
    expect(posted()[1]).toEqual(["/api/view/open", { ...INBOX, first: 195, count: 200 }]);
    expect(keys(r)).toEqual(rows(195, 395).map((x) => x.key));
    expect(r.total).toBe(995);
  });

  it("stops at the list's end", async () => {
    const { shown } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 30, [0, 30], 30)));
    const r = await shown(INBOX, 0, 200);
    expect(r.rows).toHaveLength(30);
    expect(r.total).toBe(30);
  });

  it("opens the list afresh at its first window, and lets the view it had go", async () => {
    const { shown } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250]))).mockResolvedValueOnce(opened(2, batch(0, 250, [0, 250]))).mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    await shown(INBOX, 0, 200);
    expect(posted().map(([path]) => path)).toEqual(["/api/view/open", "/api/view/open", "/api/view/close"]);
    expect(posted()[2]).toEqual(["/api/view/close", { view: 1 }]);
  });

  it("opens a view the server let go again, at the window asked for", async () => {
    const { shown } = await load();
    api.post
      .mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250]), { syncing: true }))
      .mockRejectedValueOnce(new ApiError(404, { detail: "This list is no longer open." }))
      .mockResolvedValueOnce(opened(2, batch(150, 450, [150, 450]), { syncing: true }))
      .mockResolvedValue({ ok: true });
    await shown(INBOX, 0, 200);
    const r = await shown(INBOX, 200, 200);
    expect(posted()[2]).toEqual(["/api/view/open", { ...INBOX, first: 200, count: 200 }]);
    expect(keys(r)).toEqual(rows(200, 400).map((x) => x.key));
    expect(r.syncing).toBe(false);     // a later page says nothing of the sync: the first said it
  });

  it("passes on any other failure", async () => {
    const { shown } = await load();
    api.post.mockResolvedValueOnce(opened(1, batch(0, 250, [0, 250]))).mockRejectedValueOnce(new ApiError(500, {}));
    await shown(INBOX, 0, 200);
    await expect(shown(INBOX, 200, 200)).rejects.toMatchObject({ status: 500 });
  });

  it("holds a view for each list, and lets the oldest go past eight", async () => {
    const { shown } = await load();
    let view = 0;
    api.post.mockImplementation(async (path: string) => (path === "/api/view/open" ? opened(++view, batch(0, 10, [0, 10], 10)) : { ok: true }));
    for (let n = 0; n < 9; n++) await shown({ list: "folder", account: A, folder: `F${n}`, grouped: false }, 0, 200);
    await shown({ list: "inboxes", grouped: true }, 0, 200);
    const closed = posted().filter(([path]) => path === "/api/view/close").map(([, body]) => body);
    expect(closed).toEqual([{ view: 1 }, { view: 2 }]);
  });
});
