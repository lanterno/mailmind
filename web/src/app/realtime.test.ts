import type { QueryClient } from "@tanstack/react-query";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Held } from "../features/mailbox/listView";
import { cleanup, renderHook, testClient } from "../lib/testing/renderHook";

const heard = vi.hoisted(() => ({ newMail: vi.fn(), snoozeWake: vi.fn(), draftReady: vi.fn(), toast: vi.fn() }));
vi.mock("../features/assistant/NewMail", () => ({ onNewMail: heard.newMail, onSnoozeWake: heard.snoozeWake }));
vi.mock("../features/compose/draftAhead", () => ({ onDraftReady: heard.draftReady }));
vi.mock("../lib/toast", async (real) => ({ ...(await real<typeof import("../lib/toast")>()), toast: heard.toast }));

// The server's stream as a test drives it: what it sends, and when it drops and comes back.
class Stream {
  static last: Stream | undefined;
  readonly listeners = new Map<string, ((e: MessageEvent<string>) => void)[]>();
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  readonly url: string;
  constructor(url: string) {
    this.url = url;
    Stream.last = this;
  }
  addEventListener(topic: string, fn: (e: MessageEvent<string>) => void) {
    this.listeners.set(topic, [...(this.listeners.get(topic) ?? []), fn]);
  }
  close() {
    this.closed = true;
  }
}
const stream = () => Stream.last!;
const send = (topic: string, data: object = {}) => act(async () => {
  for (const fn of stream().listeners.get(topic) ?? []) fn({ data: JSON.stringify(data) } as MessageEvent<string>);
});
const drops = () => act(async () => stream().onerror?.());
const comesBack = () => act(async () => stream().onopen?.());

const page = { hidden: false };
let qc: QueryClient;
const reads = () => vi.mocked(qc.invalidateQueries).mock.calls.map(([f]) => [(f!.queryKey as string[])[0], f!.refetchType]);
const readKeys = () => reads().map(([key]) => key);

async function open(build = "b1") {
  vi.resetModules();
  vi.stubGlobal("document", { get hidden() { return page.hidden; }, querySelector: () => ({ content: build }), body: { classList: { toggle: () => false }, dataset: {} } });
  vi.stubGlobal("location", { pathname: "/all", search: "" });
  vi.stubGlobal("EventSource", Stream);
  const realtime = await import("./realtime");
  qc = testClient();
  vi.spyOn(qc, "invalidateQueries");
  await renderHook(() => realtime.useRealtime(), { client: qc });
  return realtime;
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  page.hidden = false;
  Stream.last = undefined;
  Object.values(heard).forEach((fn) => fn.mockReset());
});
afterEach(async () => {
  await cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("what the stream says changed", () => {
  it("listens on the page's one stream", async () => {
    await open();
    expect(stream().url).toBe("/api/events");
  });
  it("new mail reads the lists again at once, and the digest a moment later", async () => {
    await open();
    await send("new-mail", { account: "a@example.test", folder: "INBOX", count: 1 });
    expect(readKeys()).toEqual(["messages", "thread", "folders", "screener", "tidy", "stats"]);
    await act(async () => vi.advanceTimersByTime(400));
    expect(readKeys()).toContain("digest");
  });
  it("reads the digest once for a burst of changes, not once a change", async () => {
    await open();
    for (const topic of ["flags-changed", "mute", "undo-done", "followup"]) {
      await send(topic);
      await act(async () => vi.advanceTimersByTime(100));
    }
    await act(async () => vi.advanceTimersByTime(400));
    expect(readKeys().filter((k) => k === "digest")).toHaveLength(1);
    expect(readKeys().filter((k) => k === "messages")).toHaveLength(4);
  });
  it("in a tab nobody is looking at, marks what changed and reads none of it until the tab is back", async () => {
    await open();
    page.hidden = true;
    await send("new-mail");
    expect(reads().every(([, how]) => how === "none")).toBe(true);
    page.hidden = false;
    await send("new-mail");
    expect(reads().at(-1)).toEqual(["stats", "active"]);
  });
  it("mail gone from a server reads the lists again as new mail does", async () => {
    await open();
    await send("reconcile", { account: "a@example.test", pruned: 2 });
    expect(readKeys()).toEqual(["messages", "thread", "folders", "screener", "tidy", "stats"]);
  });
  it("reads the conversation open again whatever changed in the mail: what came in it, a reply sent or saved, one read elsewhere", async () => {
    await open();
    const said: [string, object][] = [
      ["new-mail", { account: "a@example.test", folder: "INBOX", count: 1 }],
      ["reconcile", { account: "a@example.test", folder: "Sent Mail", pruned: 1 }],
      ["folder-synced", { account: "a@example.test", folder: "Archive", ok: true, new: 0 }],
      ["flags-changed", { account: "a@example.test", folder: "INBOX" }],
    ];
    for (const [topic, data] of said) {
      vi.mocked(qc.invalidateQueries).mockClear();
      await send(topic, data);
      expect(readKeys()).toContain("thread");
    }
    vi.mocked(qc.invalidateQueries).mockClear();
    await send("summarized");                              // no mail changed
    expect(readKeys()).not.toContain("thread");
  });
  it("an account removed reads its own lists no more, and the digest at once to take it off the rail", async () => {
    await open();
    await send("reconcile", { account: "bo@example.test", pruned: 3, removed: true });
    expect(readKeys()).toEqual(["messages", "thread", "folders", "screener", "tidy", "stats", "digest"]);
    const folders = vi.mocked(qc.invalidateQueries).mock.calls[2]![0]!;
    const reads = (key: string[]) => folders.predicate!({ queryKey: key } as never);
    expect(reads(["folders", "bo@example.test"])).toBe(false);
    expect(reads(["folders", "a@example.test"])).toBe(true);
    expect(reads(["folders", "__across__"])).toBe(true);
  });
  it("a finished sync reads the counts, the documents and the labels again", async () => {
    await open();
    await send("sync-done");
    expect(readKeys()).toEqual(["digest", "folders", "documents", "labels"]);
    vi.mocked(qc.invalidateQueries).mockClear();
    await send("sync-done", { account: "a@example.test", kept: 0, junk: 0 });
    expect(readKeys()).toEqual(["digest", "folders", "documents", "labels"]);
  });
  it("a first sync that stored mail shows it in the lists open, though it says no new mail", async () => {
    await open();
    await send("sync-done", { account: "a@example.test", kept: 500, junk: 0 });
    expect(readKeys()).toEqual(["messages", "thread", "screener", "tidy", "digest", "folders", "documents", "labels"]);
    expect(heard.newMail).not.toHaveBeenCalled();
    vi.mocked(qc.invalidateQueries).mockClear();
    await send("sync-done", { account: "a@example.test", kept: 0, junk: 3 });
    expect(readKeys()).toContain("messages");                      // junk it filed is mail a list shows too
  });
  it("summaries landing read the lists, their tabs and Tidy again at once, and the brief's tallies a moment later", async () => {
    await open();
    await send("summarized", { count: 9 });
    expect(readKeys()).toEqual(["messages", "tidy"]);
    await act(async () => vi.advanceTimersByTime(400));
    expect(readKeys()).toEqual(["messages", "tidy", "digest"]);
  });
  it("summaries landing beside mail changing read the digest once for both", async () => {
    await open();
    await send("new-mail");
    await send("summarized", { count: 1 });
    await act(async () => vi.advanceTimersByTime(400));
    expect(readKeys().filter((k) => k === "digest")).toHaveLength(1);
  });
  it("a server that didn't answer reads the status again, and nothing else", async () => {
    await open();
    await send("sync-trouble", { account: "a@example.test" });
    expect(readKeys()).toEqual(["digest"]);
  });
  it("a change landing reads the lists and the tray again, and says nothing", async () => {
    await open();
    await send("commands-changed");
    expect(readKeys()).toEqual(expect.arrayContaining(["messages", "folders", "pending"]));
    expect(heard.toast).not.toHaveBeenCalled();
  });
  it("a change given back after its answer says what it couldn't do and why", async () => {
    await open();
    await send("commands-changed", { given_back: { op: "archive", why: "refused" } });
    expect(readKeys()).toEqual(expect.arrayContaining(["messages", "pending"]));
    expect(heard.toast).toHaveBeenCalledExactlyOnceWith("Couldn’t archive — the server refused it");
  });
  it("in a tab nobody is looking at, a change given back is said, and read once the tab is back", async () => {
    await open();
    page.hidden = true;
    await send("commands-changed", { given_back: { op: "flag", why: "refused" } });
    await act(async () => vi.advanceTimersByTime(400));
    expect(heard.toast).toHaveBeenCalledExactlyOnceWith("Couldn’t change a flag — the server refused it");
    expect(readKeys()).toContain("messages");
    expect(reads().every(([, how]) => how === "none")).toBe(true);
  });
  it("an Undo with nothing left to take back is offered no more, and nothing is read for it", async () => {
    await open();
    const { offerUndo, undoFloat } = await import("../features/mailbox/offers");
    offerUndo("Archived", "command:1");
    await send("undo-gone", { group: "command:1" });
    expect(undoFloat.shown.get()).toBeNull();
    expect(reads()).toEqual([]);
  });
  it("the outbox and to-dos each read their own again", async () => {
    await open();
    await send("outbox");
    await send("tasks-changed");
    expect(readKeys()).toEqual(["outbox", "pending", "tasks"]);
  });
  it("hands new mail to the pill with where you are, whether the AI is on and the account's own name", async () => {
    await open();
    qc.setQueryData(["digest"], { ai: { engine: "api" }, aliases: { "a@example.test": "Ada" }, accounts: ["bo@example.test", "a@example.test"] });
    await send("new-mail", { account: "a@example.test", count: 2 });
    const [said, route, ai, nameOf, listed] = heard.newMail.mock.calls[0]!;
    expect(said).toEqual({ account: "a@example.test", count: 2 });
    expect(route.source).toEqual({ kind: "allInboxes" });
    expect(ai).toBe(true);
    expect(nameOf("a@example.test")).toBe("Ada");
    expect(nameOf("bo@example.test")).toBe("bo");
    expect(listed).toEqual(["bo@example.test", "a@example.test"]);     // whose place in it keys when each Inbox was looked at
  });
  it("says the AI is off when the digest says so, or hasn't come", async () => {
    await open();
    await send("new-mail");
    expect(heard.newMail.mock.calls[0]![2]).toBe(false);
    qc.setQueryData(["digest"], { ai: { engine: "none" }, aliases: {} });
    await send("new-mail");
    expect(heard.newMail.mock.calls[1]![2]).toBe(false);
  });
  it("passes woken snoozes and a written reply on by what they name", async () => {
    await open();
    await send("snooze-wake", { accounts: ["a@example.test"], count: 3 });
    expect(heard.snoozeWake).toHaveBeenCalledWith({ accounts: ["a@example.test"], count: 3 }, expect.objectContaining({ source: { kind: "allInboxes" } }), []);
    qc.setQueryData(["digest"], { ai: { engine: "none" }, accounts: ["a@example.test"] });
    await send("snooze-wake", { accounts: ["a@example.test"], count: 1 });
    expect(heard.snoozeWake).toHaveBeenLastCalledWith({ accounts: ["a@example.test"], count: 1 }, expect.objectContaining({ source: { kind: "allInboxes" } }), ["a@example.test"]);
    await send("draft-ready", { key: 42 });
    expect(heard.draftReady).toHaveBeenCalledWith(42);
  });
});

describe("a folder's read finishing", () => {
  const heldOf = (sync: Partial<Held>): Held => ({
    view: 1, first: 0, asked: { first: 0, count: 50 }, read: 1, total: 0, rows: [], counts: null, leavesOut: { snoozed: true, muted: true },
    syncing: false, syncFailed: false, catchingUp: false, ...sync,
  });

  it("reads the lists again when it went well", async () => {
    await open();
    await send("folder-synced", { account: "a@example.test", folder: "INBOX", ok: true });
    expect(readKeys()).toContain("messages");
  });
  it("says it failed on that folder's list and stays, rather than read it again for as long as the server says no", async () => {
    await open();
    const key = ["messages", "folder", "a@example.test", "Lists", true, ""];
    qc.setQueryData(key, heldOf({ syncing: true, catchingUp: true }));
    await send("folder-synced", { account: "a@example.test", folder: "Lists", ok: false });
    expect(qc.getQueryData<Held>(key)).toMatchObject({ syncing: false, catchingUp: false, syncFailed: true });
    expect(qc.invalidateQueries).not.toHaveBeenCalled();
  });
  it("stops All inboxes waiting on it without calling that a failure, and leaves other folders be", async () => {
    await open();
    const all = ["messages", "all", false, "needs_you"], other = ["messages", "folder", "a@example.test", "INBOX", true, "needs_you"];
    qc.setQueryData(all, heldOf({ syncing: true }));
    qc.setQueryData(other, heldOf({ syncing: true }));
    await send("folder-synced", { account: "a@example.test", folder: "Lists", ok: false });
    expect(qc.getQueryData<Held>(all)).toMatchObject({ syncing: false, syncFailed: false });
    expect(qc.getQueryData<Held>(other)).toMatchObject({ syncing: true });
  });
});

describe("a list held as the core's view", () => {
  const fetchMock = vi.fn<typeof fetch>();
  const key = ["messages", "folder", "a@example.test", "INBOX", true, ""];
  const held = (over: Partial<Held> = {}): Held => ({
    view: 7, first: 0, asked: { first: 0, count: 50 }, read: 1, total: 0, rows: [], counts: null, leavesOut: { snoozed: true, muted: true },
    syncing: false, syncFailed: false, catchingUp: false, ...over,
  });
  // The list on screen: a query something watches, which reads nothing of its own.
  async function onScreen(data: Held) {
    await open();
    fetchMock.mockReset().mockImplementation(async () =>
      new Response(JSON.stringify({ batch: null }), { headers: { "Content-Type": "application/json" } }));
    vi.stubGlobal("fetch", fetchMock);
    qc.setQueryData(key, data);
    const { QueryObserver } = await import("@tanstack/react-query");
    return new QueryObserver(qc, { queryKey: key, queryFn: () => new Promise<never>(() => undefined), staleTime: Infinity }).subscribe(() => undefined);
  }
  // Whether the stream's last word read `query` again.
  const readAgain = (query: unknown[]) => {
    const it = qc.getQueryCache().find({ queryKey: query, exact: true })!;
    return vi.mocked(qc.invalidateQueries).mock.calls.some(([f]) =>
      (f!.queryKey as string[])[0] === "messages" && (f!.predicate?.(it) ?? true));
  };
  const askedOf = () => fetchMock.mock.calls.map(([url]) => String(url));

  it("hears new mail from its view, which sends only what moved, rather than open the list again", async () => {
    const stop = await onScreen(held());
    await send("new-mail", { account: "a@example.test", folder: "INBOX", count: 1 });
    expect(askedOf()).toEqual(["/api/view/hear"]);
    expect(JSON.parse(String(fetchMock.mock.calls[0]![1]!.body))).toEqual({ view: 7 });
    expect(readAgain(key)).toBe(false);
    stop();
  });
  it("hears a change that landed, a resync and summaries landing alike", async () => {
    const stop = await onScreen(held());
    for (const topic of ["commands-changed", "resync", "summarized"]) await send(topic);
    await send("commands-changed", { given_back: { op: "flag", why: "refused" } });
    expect(askedOf()).toEqual(Array.from({ length: 4 }, () => "/api/view/hear"));
    expect(readAgain(key)).toBe(false);
    stop();
  });
  it("opens again while its folder is still being read, so it says how that went", async () => {
    const stop = await onScreen(held({ syncing: true }));
    await send("new-mail");
    expect(askedOf()).toEqual([]);
    expect(readAgain(key)).toBe(true);
    stop();
  });
  it("in a tab nobody is looking at, hears nothing and is read once the tab is back", async () => {
    const stop = await onScreen(held());
    page.hidden = true;
    await send("new-mail");
    expect(askedOf()).toEqual([]);
    expect(reads()[0]).toEqual(["messages", "none"]);
    expect(readAgain(key)).toBe(true);
    stop();
  });
});

describe("while the stream is down", () => {
  it("reads the outbox and the to-dos on a timer, and the digest on a slower one", async () => {
    await open();
    await comesBack();
    await drops();
    await act(async () => vi.advanceTimersByTime(20_000));
    expect(readKeys()).toEqual(["outbox", "pending"]);
    await act(async () => vi.advanceTimersByTime(25_000));
    expect(readKeys()).toEqual(["outbox", "pending", "outbox", "pending", "digest"]);
  });
  it("reads on the timer before the stream has ever opened", async () => {
    await open();
    await act(async () => vi.advanceTimersByTime(20_000));
    expect(readKeys()).toEqual(["outbox", "pending"]);
  });
  it("stops reading on the timer once the stream is back, and the server's resync reads everything again", async () => {
    await open();
    await drops();
    await act(async () => vi.advanceTimersByTime(20_000));
    await comesBack();
    vi.mocked(qc.invalidateQueries).mockClear();
    await act(async () => vi.advanceTimersByTime(90_000));
    expect(readKeys()).toEqual([]);
    await send("resync");
    await act(async () => vi.advanceTimersByTime(400));
    expect(readKeys()).toEqual(expect.arrayContaining(["messages", "folders", "screener", "tidy", "digest"]));
  });
  it("reads nothing on the timer in a tab nobody is looking at", async () => {
    await open();
    await drops();
    page.hidden = true;
    await act(async () => vi.advanceTimersByTime(90_000));
    expect(readKeys()).toEqual([]);
  });
});

describe("a stream that drops", () => {
  const fetchMock = vi.fn<typeof fetch>();
  const assign = vi.fn();
  const answer = (status: number, body: object) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  // The page opened, with the server's answers to the shell's probe, at /all.
  async function openAnswering(shell: () => Promise<Response>) {
    await open();
    fetchMock.mockReset().mockImplementation(shell);
    assign.mockReset();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("location", { pathname: "/all", search: "", assign });
    vi.stubGlobal("sessionStorage", { getItem: () => null, setItem: () => {}, removeItem: () => {} });
  }

  it("asks the shell why, and a session ended sends the browser to sign in, to come back here", async () => {
    await openAnswering(async () => answer(401, { type: "/problems/sign-in", status: 401, login: "/auth/login" }));
    await drops();
    expect(fetchMock.mock.calls[0]![0]).toBe("/api/shell");
    expect(assign).toHaveBeenCalledExactlyOnceWith("/auth/login?next=%2Fall");
  });

  it("with the server there and the session live, leaves the stream to come back on its own", async () => {
    await openAnswering(async () => answer(200, { shell: "webmail" }));
    await drops();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(assign).not.toHaveBeenCalled();
    expect(stream().closed).toBe(false);
    await comesBack();
    vi.mocked(qc.invalidateQueries).mockClear();
    await act(async () => vi.advanceTimersByTime(45_000));
    expect(readKeys()).toEqual([]);                                     // up again: nothing read on the timer
  });

  it("with the server gone, goes on reading on the timer until it is back", async () => {
    await openAnswering(async () => { throw new TypeError("Failed to fetch"); });
    await drops();
    expect(assign).not.toHaveBeenCalled();
    await act(async () => vi.advanceTimersByTime(20_000));
    expect(readKeys()).toEqual(["outbox", "pending"]);
  });

  it("asks once at a time, however often the stream tries and fails", async () => {
    let answered: (r: Response) => void = () => {};
    await openAnswering(() => new Promise<Response>((done) => { answered = done; }));
    await drops();
    await drops();
    await drops();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await act(async () => answered(answer(200, { shell: "webmail" })));
    await drops();
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("a tab left open", () => {
  it("offers a reload when the server is on another build", async () => {
    const { newBuild } = await open("b1");
    await send("hello", { build: "b1" });
    expect(newBuild.get()).toBe(false);
    await send("hello", {});
    expect(newBuild.get()).toBe(false);
    await send("hello", { build: "b2" });
    expect(newBuild.get()).toBe(true);
  });
  it("closes the stream and stops its timers when it goes", async () => {
    await open();
    await drops();
    await send("new-mail");
    vi.mocked(qc.invalidateQueries).mockClear();
    await cleanup();
    expect(stream().closed).toBe(true);
    await act(async () => vi.advanceTimersByTime(90_000));
    expect(readKeys()).toEqual([]);
  });
});
