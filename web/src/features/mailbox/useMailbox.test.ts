import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ListSource, Route } from "../../app/route";
import { alone, conversationOf, copyId, copyOf } from "../../lib/copy";
import { cleanup, renderHook, testClient } from "../../lib/testing/renderHook";
import type { Held } from "./listView";
import type { Row } from "./rows";

const A = "ada@example.test", B = "bo@example.test";

// Where you are, what the server has answered, and what each verb was asked to do.
const the = vi.hoisted(() => ({
  route: { source: null, opened: null } as Route,
  pages: [] as { rows: Row[] }[],
  gone: new Set() as ReadonlySet<string>,    // the copies on their way out, which `pages` leave out
  held: null as Held | null,           // the list held as the core's view, where it is one: its rows are `pages`'
  asked: [] as unknown[],              // what the list was last asked for: its tab and the row it keeps
  digest: { accounts: ["ada@example.test"], aliases: {} } as object | undefined,
  folders: undefined as { folders: { name: string; role: string }[] } | undefined,
  views: [] as { id: string; name: string; q: string }[],
  grouped: true,
  phone: false,
  go: vi.fn(),
  toast: vi.fn(),
  warmBody: vi.fn(),
  rowAt: vi.fn(),                      // the row a held list shows the window of, as it is in
}));
const verbs = vi.hoisted(() => Object.fromEntries([
  "fileRow", "bulk", "moveRow", "moveMarked", "undo", "star", "setSeen", "mute", "unmute", "dismissFollowup", "replyLater",
  "replyLaterDone", "snooze", "unsnooze", "toggleMark",
].map((name) => [name, vi.fn()])));

vi.mock("../../app/route", async (real) => ({ ...(await real<typeof import("../../app/route")>()), go: the.go, useRoute: () => the.route, currentRoute: () => the.route }));
vi.mock("../../lib/toast", () => ({ toast: the.toast }));
vi.mock("../../lib/prefs", async () => {
  const { createStore } = await import("../../lib/store");
  const conversations = createStore(true);
  return { pref: () => ({ ...conversations, get: () => the.grouped, useValue: () => the.grouped }) };
});
vi.mock("./data", () => ({
  useDigest: () => ({ data: the.digest, isLoadingError: false, refetch: vi.fn() }),
  useMessages: (...asked: unknown[]) => {
    the.asked = asked.slice(2);
    return {
      rows: the.pages.flatMap((p) => p.rows), gone: the.gone, held: the.held, syncing: false, syncFailed: false, catchingUp: false, error: undefined,
      isSuccess: true, isPending: false, isError: false, isFetching: false, refetch: vi.fn(), show: vi.fn(), rowAt: the.rowAt,
    };
  },
  useFolders: () => ({ data: the.folders }),
  useEveryAccountsFolders: () => new Map(),
  useViews: () => ({ data: { views: the.views } }),
  warmBody: the.warmBody,
}));
vi.mock("./actions", async () => {
  const { createStore } = await import("../../lib/store");
  return { ...verbs, marked: createStore([]), moveAsk: createStore(null), clearMarks: vi.fn(), unmark: vi.fn() };
});

const row = (key: number, over: Partial<Row> = {}): Row => {
  const r = {
    key, uid: key * 10, account: A, folder: "INBOX", fromName: "Bo", fromAddr: B, sentTo: [], sentToMore: 0, subject: `s${key}`, snippet: "", when: "", ts: null, date: "",
    seen: true, flagged: false, hasAttach: false, isJunk: false, replyWorthy: false, bucket: null, threadId: "", count: 1, threadCount: 1,
    whole: Boolean(over.threadId) && (over.count ?? 1) > 1, action: "", summary: "", needsYou: true, ...over,
  };
  return { ...r, id: copyId(r) };
};
const listing = (...rows: Row[]) => [{ rows }];
// What the page holds of a list, as its view says, a folder's unless `over` says otherwise.
const heldAs = (over: Partial<Held>): Held => ({
  view: 1, first: 0, asked: { first: 0, count: 10 }, read: 1, total: 0, rows: [], counts: null, leavesOut: { snoozed: true, muted: true },
  syncing: false, syncFailed: false, catchingUp: false, ...over,
});
const inbox: ListSource = { kind: "folder", account: A, folder: "INBOX" };
const lists: ListSource = { kind: "folder", account: A, folder: "Lists" };
const message = (r: Row) => ({ kind: "message" as const, key: r.key, folder: r.folder, uid: r.uid });
// How a command names a row: its conversation where the row stands for a whole one, else its message alone.
const named = (r: Row, thread?: string) => (thread ? conversationOf(r, r.account, thread) : alone(r));
const kept = new Map<string, string>();

let mailbox: typeof import("./useMailbox");
const client = testClient();
const open = () => renderHook(() => mailbox.useMailbox(), { client });
const wentTo = () => the.go.mock.calls.map(([route, how]) => ({ ...(route as Route), ...(how ?? {}) }));

beforeEach(async () => {
  Object.assign(the, { route: { source: inbox, opened: null }, pages: [], gone: new Set(), held: null, asked: [], digest: { accounts: [A], aliases: {} }, folders: undefined, views: [], grouped: true, phone: false });
  [the.go, the.toast, the.warmBody, the.rowAt, ...Object.values(verbs)].forEach((fn) => fn.mockReset());
  kept.clear();
  client.clear();
  vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) });
  vi.stubGlobal("matchMedia", () => ({ matches: the.phone }));
  vi.resetModules();
  mailbox = await import("./useMailbox");
  const { marked, moveAsk } = await import("./actions");     // a mocked module outlives resetModules
  marked.set([]);
  moveAsk.set(null);
});
afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

describe("the Inbox", () => {
  it("opens on the tab you last chose, Needs you the first time", async () => {
    the.pages = listing(row(1), row(2, { needsYou: false, seen: false }));
    expect((await open()).result.rows.map((r) => r.key)).toEqual([1]);
    await cleanup();
    kept.set("mm_inbox_tab", "unread");
    vi.resetModules();
    mailbox = await import("./useMailbox");
    expect((await open()).result.rows.map((r) => r.key)).toEqual([2]);
  });
  it("keeps the tab you choose for next time", async () => {
    the.pages = listing(row(1), row(2, { needsYou: false }));
    const m = await open();
    await act(async () => mailbox.setInboxTab("all"));
    expect(m.result.rows.map((r) => r.key)).toEqual([1, 2]);
    expect(kept.get("mm_inbox_tab")).toBe("all");
  });
  it("keeps the message you opened in view though the tab would leave it out", async () => {
    const quiet = row(2, { needsYou: false });
    the.pages = listing(row(1), quiet);
    the.route = { source: inbox, opened: message(quiet) };
    expect((await open()).result.rows.map((r) => r.key)).toEqual([1, 2]);
  });
  it("shows a search whole, whatever the tab", async () => {
    the.pages = listing(row(1), row(2, { needsYou: false }));
    the.route = { source: { kind: "search", q: "bo", account: A }, opened: null };
    expect((await open()).result.rows.map((r) => r.key)).toEqual([1, 2]);
  });
});

describe("moving through the list", () => {
  it("opens the first row with nothing open, and the next after the one open", async () => {
    the.pages = listing(row(1), row(2), row(3));
    (await open()).result.move(1);
    expect(wentTo()[0]!.opened).toEqual(message(row(1)));
    the.route = { source: inbox, opened: message(row(1)) };
    (await open()).result.move(1);
    expect(wentTo()[1]).toMatchObject({ opened: message(row(2)), replace: true });
  });
  it("goes up from the Inbox's first row to today's brief", async () => {
    the.pages = listing(row(1), row(2));
    the.route = { source: inbox, opened: message(row(1)) };
    (await open()).result.move(-1);
    expect(wentTo()).toEqual([{ source: inbox, opened: null, brief: true }]);
  });
  it("stays on a folder's first row going up, and on its last going down", async () => {
    the.pages = listing(row(1, { folder: "Lists" }), row(2, { folder: "Lists" }));
    the.route = { source: lists, opened: message(row(1, { folder: "Lists" })) };
    const m = (await open()).result;
    the.go.mockReset();
    m.move(-1);
    expect(wentTo()[0]!.opened).toEqual(message(row(1, { folder: "Lists" })));
    the.route = { source: lists, opened: message(row(2, { folder: "Lists" })) };
    (await open()).result.move(5);
    expect(wentTo().at(-1)!.opened).toEqual(message(row(2, { folder: "Lists" })));
  });
  it("opens the next unread either way, and says when there's none", async () => {
    the.pages = listing(row(1, { seen: false }), row(2), row(3), row(4, { seen: false }));
    the.route = { source: { kind: "search", q: "x", account: A }, opened: message(row(2)) };
    const m = (await open()).result;
    expect(m.moveUnread(1)).toBe(true);
    expect(m.moveUnread(-1)).toBe(true);
    expect(wentTo().map((w) => w.opened)).toEqual([message(row(4)), message(row(1))]);
    the.pages = listing(row(1), row(2));
    expect((await open()).result.moveUnread(1)).toBe(false);
  });
  it("opens a conversation whole where its row stands for one, and as its message where it doesn't, as in a search", async () => {
    const thread = row(1, { threadId: "t1", count: 3 });
    the.pages = listing(thread);
    (await open()).result.open(thread);
    expect(wentTo()[0]!.opened).toEqual({ kind: "thread", id: "t1", account: A, key: 1, folder: "INBOX", uid: 10 });
    the.route = { source: { kind: "search", q: "x", account: A }, opened: null };
    (await open()).result.open({ ...thread, whole: false });
    expect(wentTo()[1]!.opened).toEqual(message(thread));
  });
  it("warms the next two rows' bodies", async () => {
    the.pages = listing(row(1), row(2), row(3), row(4));
    the.route = { source: inbox, opened: message(row(1)) };
    await open();
    expect(the.warmBody.mock.calls.map(([r]) => (r as Row).key)).toEqual([2, 3]);
  });
});

describe("opening a folder", () => {
  it("opens its first message on a desktop, once", async () => {
    the.pages = listing(row(1, { folder: "Lists" }), row(2, { folder: "Lists" }));
    the.route = { source: lists, opened: null };
    const m = await open();
    expect(wentTo()).toEqual([{ source: lists, opened: message(row(1, { folder: "Lists" })), replace: true }]);
    await m.rerender(undefined);
    expect(the.go).toHaveBeenCalledTimes(1);
  });
  it("stays on the list on a phone, and the Inbox on the brief", async () => {
    the.pages = listing(row(1, { folder: "Lists" }));
    the.phone = true;
    the.route = { source: lists, opened: null };
    await open();
    the.phone = false;
    the.pages = listing(row(1));
    the.route = { source: inbox, opened: null };
    await open();
    expect(the.go).not.toHaveBeenCalled();
  });
  it("moves on from a draft that was saved again or discarded and is no longer in the list", async () => {
    the.folders = { folders: [{ name: "Drafts", role: "drafts" }] };
    const next = row(5, { folder: "Drafts" });
    the.pages = listing(next);
    the.route = { source: { kind: "folder", account: A, folder: "Drafts" }, opened: { kind: "message", key: 4, folder: "Drafts", uid: 40 } };
    await open();
    expect(wentTo()).toEqual([{ source: the.route.source, opened: message(next), replace: true, unasked: true }]);
  });
});

describe("filing what you are reading", () => {
  it("goes on to the next row, or the one before at the end", async () => {
    the.pages = listing(row(1), row(2), row(3));
    the.route = { source: inbox, opened: message(row(2)) };
    (await open()).result.fileOpen("archive");
    expect(verbs.fileRow).toHaveBeenCalledWith(client, "archive", named(row(2)), { source: inbox, opened: message(row(3)) }, undefined);
    the.route = { source: inbox, opened: message(row(3)) };
    (await open()).result.fileOpen("trash");
    expect(verbs.fileRow!.mock.calls[1]![3]).toEqual({ source: inbox, opened: message(row(2)) });
  });
  it("files a conversation open whole by its name, as its row stands for it", async () => {
    const thread = row(1, { threadId: "t1", count: 2 });
    the.pages = listing(thread);
    the.route = { source: inbox, opened: { kind: "thread", id: "t1", account: A, key: 1, folder: "INBOX", uid: 10 } };
    (await open()).result.fileOpen("archive");
    expect(verbs.fileRow!.mock.calls[0]![2]).toEqual(named(thread, "t1"));
  });
  it("leaves you where you are filing a row you aren't reading", async () => {
    the.pages = listing(row(1), row(2));
    the.route = { source: inbox, opened: message(row(1)) };
    (await open()).result.file(named(row(2)), "archive");
    expect(verbs.fileRow!.mock.calls[0]![3]).toBeNull();
  });
  it("files the marked rows, going on past them when what you read is among them", async () => {
    the.pages = listing(row(1), row(2), row(3), row(4));
    the.route = { source: inbox, opened: message(row(2)) };
    const { marked } = await import("./actions");
    marked.set([row(2), row(3)]);
    (await open()).result.bulk("trash");
    const [, verb, rows, , after] = verbs.bulk!.mock.calls[0]!;
    expect([verb, (rows as Row[]).map((r) => r.key), after]).toEqual(["trash", [2, 3], { source: inbox, opened: message(row(4)) }]);
  });
});

describe("a conversation being read whose row is another message's now", () => {
  const reading = (key: number) => ({ kind: "thread" as const, id: "t1", account: A, key, folder: "INBOX", uid: key * 10 });
  it("goes with its row as mail arrives in it, and not before", async () => {
    the.pages = listing(row(3), row(1, { threadId: "t1", count: 2 }));
    the.route = { source: inbox, opened: reading(1) };
    const m = await open();
    expect(the.go).not.toHaveBeenCalled();
    the.pages = listing(row(4, { threadId: "t1", count: 3 }), row(3));
    await m.rerender(undefined);
    expect(the.go.mock.calls).toEqual([[{ source: inbox, opened: reading(4) }, { replace: true, unasked: true }]]);
  });
  it("follows no row of another account's or folder's, nor in a list of messages or a search", async () => {
    the.pages = listing(row(4, { threadId: "t1", count: 3, account: B }));
    the.route = { source: inbox, opened: reading(1) };
    await open();
    // Opened from a to-do over Sent's list, by its message in the Inbox: filing it takes the Inbox's, not one's own replies.
    the.pages = listing(row(4, { threadId: "t1", count: 2, folder: "Sent" }));
    the.route = { source: { kind: "folder", account: A, folder: "Sent" }, opened: reading(1) };
    await open();
    the.pages = listing(row(4, { threadId: "t1", count: 3 }));
    the.route = { source: { kind: "search", q: "lunch", account: A }, opened: reading(1) };
    await open();
    the.grouped = false;
    the.route = { source: inbox, opened: reading(1) };
    await open();
    expect(the.go).not.toHaveBeenCalled();
  });
  it("leaves a message open alone, whose conversation grew: filing it files what was read", async () => {
    the.pages = listing(row(4, { threadId: "t1", count: 2 }));
    the.route = { source: inbox, opened: message(row(1)) };
    await open();
    expect(the.go).not.toHaveBeenCalled();
  });
  it("goes on under the id its conversation has now, as what was opened still", async () => {
    the.pages = listing(row(1, { threadId: "t1", count: 2 }));
    the.route = { source: inbox, opened: reading(1) };
    const m = await open(), was = m.result.openedAs;
    await act(async () => m.result.goOnUnder("t2"));
    expect(the.go.mock.calls).toEqual([[{ source: inbox, opened: { ...reading(1), id: "t2" } }, { replace: true, unasked: true }]]);
    the.route = { source: inbox, opened: { ...reading(1), id: "t2" } };
    await m.rerender(undefined);
    expect(m.result.openedAs).toBe(was);
    the.route = { source: inbox, opened: { ...reading(1), id: "t3" } };
    await m.rerender(undefined);
    expect(m.result.openedAs).not.toBe(was);
  });
  it("tells its list the conversation it is read in, and of a message open alone its copy only", async () => {
    the.pages = listing(row(1, { threadId: "t1", count: 2 }));
    the.route = { source: inbox, opened: reading(1) };
    await open();
    expect(the.asked[1]).toEqual(named(row(1), "t1"));
    the.route = { source: inbox, opened: message(row(1)) };
    await open();
    expect(the.asked[1]).toEqual(named(row(1)));
  });
  it("muted or snoozed leaves only a list that holds none of it: one that goes on holding it keeps its row, and the reader stays", async () => {
    the.pages = listing(row(1), row(2), row(3));
    the.route = { source: { kind: "search", q: "from:bo", account: A }, opened: message(row(2)) };
    the.held = heldAs({ leavesOut: { snoozed: true, muted: false } });
    const m = (await open()).result, on = { source: the.route.source, opened: message(row(3)) };
    m.mute();
    m.snooze([named(row(2))], { preset: "tomorrow" });
    expect(verbs.mute!.mock.calls[0]!.slice(2)).toEqual([[], null]);
    expect(verbs.snooze!.mock.calls[0]!.slice(3)).toEqual([[row(2).id], on]);
    const { marked } = await import("./actions");
    marked.set([row(1), row(2)]);
    (await open()).result.bulk("mute");
    (await open()).result.bulk("archive");
    expect(verbs.bulk!.mock.calls.map((asked) => asked.slice(4))).toEqual([[null, true], [on, false]]);
    the.held = heldAs({ leavesOut: { snoozed: false, muted: false } });
    (await open()).result.snooze([named(row(2))], { preset: "tomorrow" });
    expect(verbs.snooze!.mock.calls[1]!.slice(3)).toEqual([[], null]);
  });
  it("snoozed from a card, or over a place that holds no list, leaves at once: what it leaves is no row of a list's", async () => {
    the.pages = listing(row(1));
    the.route = { source: { kind: "folder", account: A, folder: "__muted__" }, opened: null };
    the.held = heldAs({ leavesOut: { snoozed: false, muted: false } });
    (await open()).result.snooze([named(row(9))], { preset: "tomorrow" }, "card");
    the.pages = [];
    the.route = { source: { kind: "documents" }, opened: message(row(9)) };
    the.held = null;
    (await open()).result.snooze([named(row(9))], { preset: "tomorrow" });
    (await open()).result.mute();
    const closed = { source: the.route.source, opened: null };
    expect(verbs.snooze!.mock.calls.map((asked) => asked.slice(3))).toEqual([[[row(9).id], null], [[row(9).id], closed]]);
    expect(verbs.mute!.mock.calls[0]!.slice(2)).toEqual([[row(9).id], closed]);
  });
  it("snoozed from a menu opened before its row became another message's, leaves by the row it has now", async () => {
    the.pages = listing(row(4, { threadId: "t1", count: 3 }), row(3));
    the.held = heldAs({});
    the.route = { source: inbox, opened: reading(4) };
    (await open()).result.snooze([named(row(1), "t1")], { preset: "tomorrow" });
    expect(verbs.snooze!.mock.calls[0]!.slice(1)).toEqual(
      [[named(row(1), "t1")], { preset: "tomorrow" }, [row(4).id], { source: inbox, opened: message(row(3)) }]);
  });
});

describe("a marked row that is another message's now", () => {
  const whole = (key: number, count = 2) => row(key, { threadId: "t1", count });
  const single = (key: number) => row(key, { threadId: "t1" });

  it.each([
    ["mail came in its conversation", whole(1), whole(4, 3)],
    ["mail came that makes it one", single(1), whole(4)],
    ["the rest of its conversation was filed", whole(4), single(1)],
  ])("is marked still where %s, and a verb takes it as it is", async (_, was, now) => {
    const { marked } = await import("./actions");
    marked.set([was, row(3)]);
    the.pages = listing(now, row(2), row(3));
    const m = (await open()).result;
    expect([...m.marks]).toEqual([now.id, row(3).id]);
    m.bulk("archive");
    expect(verbs.bulk!.mock.calls[0]![2]).toEqual([now, row(3)]);
  });
  it("is unmarked by x too, by the row it has now or the one a message read alone had", async () => {
    the.pages = listing(single(1), row(2));
    the.route = { source: inbox, opened: message(single(1)) };
    const m = await open();
    m.result.mark();
    the.pages = listing(whole(4), row(2));
    await m.rerender(undefined);
    m.result.mark();
    the.route = { source: inbox, opened: { kind: "thread", id: "t1", account: A, ...copyOf(whole(4)) } };
    await m.rerender(undefined);
    m.result.mark();
    expect(verbs.toggleMark!.mock.calls).toEqual([[single(1)], [single(1)], [whole(4)]]);
  });
  it("filed, takes the reader on from the message read alone that it was", async () => {
    the.pages = listing(single(1), row(2));
    the.route = { source: inbox, opened: message(single(1)) };
    const { marked } = await import("./actions");
    marked.set([single(1)]);
    const m = await open();
    the.pages = listing(whole(4), row(2));
    await m.rerender(undefined);
    m.result.bulk("archive");
    m.result.moveTo("Lists", "Lists");
    const on = { source: inbox, opened: message(row(2)) };
    expect([verbs.bulk!.mock.calls[0]![4], verbs.moveMarked!.mock.calls[0]![5]]).toEqual([on, on]);
  });
  it("is none that x marks where what is open was opened from elsewhere", async () => {
    the.pages = listing(row(2));
    the.route = { source: inbox, opened: message(row(9)) };
    (await open()).result.mark();
    expect(verbs.toggleMark).not.toHaveBeenCalled();
  });
});

describe("what is open once its row has gone from the rows the page holds", () => {
  const four = () => [row(1), row(2), row(3), row(4)];
  const gone = async () => {
    the.pages = listing(...four());
    the.route = { source: inbox, opened: message(row(2)) };
    const m = await open();
    the.pages = listing(row(1), row(3), row(4));      // filed on another device
    await m.rerender(undefined);
    return m;
  };
  it("goes on to the rows it stood between, not from the list's top", async () => {
    const m = await gone();
    m.result.move(1);
    m.result.move(-1);
    expect(wentTo().map((r) => r.opened)).toEqual([message(row(3)), message(row(1))]);
  });
  it("filed all the same, goes on to the next, or the one before where that is gone too", async () => {
    const m = await gone();
    m.result.fileOpen("archive");
    expect(verbs.fileRow!.mock.calls[0]![3]).toEqual({ source: inbox, opened: message(row(3)) });
    the.pages = listing(row(1), row(4));
    await m.rerender(undefined);
    m.result.fileOpen("archive");
    expect(verbs.fileRow!.mock.calls[1]![3]).toEqual({ source: inbox, opened: message(row(1)) });
  });
  it("opened from elsewhere, never a row of this list, closes as it is filed", async () => {
    the.pages = listing(...four());
    the.route = { source: inbox, opened: message(row(9)) };
    (await open()).result.fileOpen("archive");
    expect(verbs.fileRow!.mock.calls[0]![3]).toEqual({ source: inbox, opened: null });
  });
});

describe("moving to a folder", () => {
  it("won't move marked mail from two accounts together", async () => {
    the.pages = listing(row(1), row(2, { account: B }));
    const { marked, moveAsk } = await import("./actions");
    marked.set([row(1), row(2, { account: B })]);
    (await open()).result.askMove();
    expect(the.toast).toHaveBeenCalledWith("Those are in different accounts — mark one account’s mail to move it");
    expect(moveAsk.get()).toBeNull();
  });
  it("offers one account's folders, from the folder marked mail shares", async () => {
    the.pages = listing(row(1), row(2), row(3, { folder: "Lists" }));
    const { marked, moveAsk } = await import("./actions");
    marked.set([row(1), row(2)]);
    (await open()).result.askMove();
    expect(moveAsk.get()).toEqual({ account: A, from: "INBOX" });
    marked.set([row(1), row(3, { folder: "Lists" })]);
    (await open()).result.askMove();
    expect(moveAsk.get()).toEqual({ account: A, from: null });
  });
  it("moves only the marked mail not already there", async () => {
    the.pages = listing(row(1), row(2, { folder: "Lists" }));
    const { marked } = await import("./actions");
    marked.set([row(1), row(2, { folder: "Lists" })]);
    (await open()).result.moveTo("Lists", "Lists");
    expect((verbs.moveMarked!.mock.calls[0]![3] as Row[]).map((r) => r.key)).toEqual([1]);
  });
});

describe("replying", () => {
  it("answers the message open", async () => {
    the.pages = listing(row(1));
    the.route = { source: inbox, opened: message(row(1)) };
    expect((await open()).result.replyTo()).toEqual({ key: 1, folder: "INBOX", uid: 10 });
  });
  it("answers a conversation's latest message that isn't yours, as the thread holds it", async () => {
    the.route = { source: inbox, opened: { kind: "thread", id: "t1", account: A, key: 3, folder: "Sent", uid: 30 } };
    const m = await open();
    expect(m.result.replyTo()).toBeNull();
    client.setQueryData(["thread", A, "t1"], { items: [{ key: 2, folder: "INBOX", uid: 20 }, { key: 3, folder: "Sent", uid: 30 }], reply_key: 2 });
    expect(m.result.replyTo()).toEqual({ key: 2, folder: "INBOX", uid: 20 });
  });
});

describe("the name a command has for a row", () => {
  it("is its conversation's where what is open is a whole one, and its copy's alone where it is a message", async () => {
    the.route = { source: inbox, opened: { kind: "thread", id: "t1", account: A, key: 3, folder: "INBOX", uid: 30 } };
    expect((await open()).result.openName).toEqual(named(row(3), "t1"));
    the.route = { source: inbox, opened: message(row(1)) };
    expect((await open()).result.openName).toEqual(named(row(1)));
    the.route = { source: inbox, opened: null };
    expect((await open()).result.openName).toBeNull();
  });
  it("is its conversation's where the core says a row stands for one, unless the person lists messages", async () => {
    const whole = row(1, { threadId: "t1", count: 3 }), draft = row(2, { threadId: "t1", count: 3, whole: false });
    const m = (await open()).result;
    expect([m.nameOf(whole), m.nameOf(draft)]).toEqual([named(whole, "t1"), named(draft)]);
    the.grouped = false;
    expect((await open()).result.nameOf(whole)).toEqual(named(whole));
  });
  it("marks a row by it, read or starred as it isn't now, and says whether it is the one open", async () => {
    const whole = row(1, { threadId: "t1", count: 3, seen: false }), other = row(2, { flagged: true });
    the.pages = listing(whole, other);
    the.route = { source: inbox, opened: { kind: "thread", id: "t1", account: A, ...copyOf(whole) } };
    const m = (await open()).result;
    m.seenRow(whole);
    m.seenRow(other);
    m.starRow(other);
    expect(verbs.setSeen!.mock.calls).toEqual([[client, named(whole, "t1"), true, true], [client, named(other), false, false]]);
    expect(verbs.star!.mock.calls).toEqual([[client, named(other), false]]);
  });
});

describe("where you are", () => {
  it("is titled by what the list is", async () => {
    const title = async (source: ListSource, folders?: typeof the.folders) => {
      the.route = { source, opened: null };
      the.folders = folders;
      return (await open()).result.title;
    };
    expect(await title({ kind: "allInboxes" })).toBe("Inbox");
    expect(await title({ kind: "search", q: "x", account: A, lane: "papertrail" })).toBe("Paper Trail");
    expect(await title({ kind: "search", q: "x", account: A })).toBe("Search");
    expect(await title({ kind: "digest", list: "needs" })).toBe("Needs you");
    expect(await title({ kind: "digest", list: "topic", label: "Travel" })).toBe("Travel");
    expect(await title({ kind: "across", folder: "__waiting__" })).toBe("Waiting");
    expect(await title({ kind: "folder", account: A, folder: "[Gmail]/All Mail" }, { folders: [{ name: "[Gmail]/All Mail", role: "all" }] })).toBe("All mail");
  });
  it("is on the folder's account, or the first account with none named", async () => {
    the.digest = { accounts: [B, A], aliases: {} };
    the.route = { source: inbox, opened: null };
    expect((await open()).result.account).toBe(A);
    the.route = { source: { kind: "search", q: "x", account: "" }, opened: null };
    expect((await open()).result.account).toBe(B);
    the.route = { source: { kind: "allInboxes" }, opened: null };
    expect((await open()).result.account).toBeUndefined();
  });
  it("goes to a virtual folder across every account from All inboxes, and to this account's own folder otherwise", async () => {
    the.route = { source: { kind: "allInboxes" }, opened: null };
    (await open()).result.goToFolder("__snoozed__");
    the.route = { source: inbox, opened: null };
    (await open()).result.goToFolder("__snoozed__");
    expect(wentTo().map((w) => w.source)).toEqual([{ kind: "across", folder: "__snoozed__" }, { kind: "folder", account: A, folder: "__snoozed__" }]);
  });
  it("searches the account it is on", async () => {
    the.route = { source: inbox, opened: null };
    (await open()).result.search("from:bo");
    expect(wentTo()[0]!.source).toEqual({ kind: "search", q: "from:bo", account: A });
  });
});

describe("a list held as the core's view", () => {
  // The view holds `n` rows from `first` (each with its place), the window shown starting at `shown`, of `total`.
  const holding = (first: number, n: number, shown: number, total: number, over: Partial<Row> = {}) => {
    const rows = Array.from({ length: n }, (_, i) => row(first + i + 1, { at: first + i, ...over }));
    the.pages = listing(...rows);
    the.held = heldAs({ first, asked: { first: shown, count: 10 }, total, rows });
    return rows;
  };

  it("holds each Inbox tab to a view of its own, keeping the row open in it; any other list is held whole", async () => {
    the.route = { source: inbox, opened: message(row(3)) };
    await open();
    expect(the.asked).toEqual(["needs_you", named(row(3))]);
    await act(async () => mailbox.setInboxTab("unread"));
    expect(the.asked[0]).toBe("unread");
    the.route = { source: lists, opened: null };
    await open();
    expect(the.asked[0]).toBeNull();
    the.route = { source: { kind: "search", q: "x", account: A }, opened: null };
    await open();
    expect(the.asked[0]).toBeNull();
  });
  it("says where the row open is among every row of its list, not of those the page holds", async () => {
    const rows = holding(100, 150, 120, 4000);
    the.route = { source: lists, opened: message(rows[30]!) };
    expect((await open()).result.place).toEqual({ at: 130, of: 4000 });
  });
  it("opens the first row shown going down with nothing of the list open", async () => {
    const rows = holding(100, 150, 130, 4000, { folder: "Lists" });
    the.route = { source: lists, opened: message(row(9999, { folder: "Lists" })) };
    (await open()).result.move(1);
    expect(wentTo()[0]!.opened).toEqual(message(rows[30]!));
  });
  it("goes up to the brief only from the Inbox's very first row, and above the first row it holds to the row before", async () => {
    const rows = holding(50, 100, 60, 4000);
    const before = row(9050, { at: 49 });
    the.rowAt.mockResolvedValue(before);
    the.route = { source: inbox, opened: message(rows[0]!) };
    const m = (await open()).result;
    await act(async () => m.move(-1));
    expect(the.rowAt).toHaveBeenCalledWith(49);
    expect(wentTo()).toEqual([{ source: inbox, opened: message(before), replace: true }]);
    the.go.mockReset();
    const top = holding(0, 100, 0, 4000);
    the.route = { source: inbox, opened: message(top[0]!) };
    (await open()).result.move(-1);
    expect(wentTo()).toEqual([{ source: inbox, opened: null, brief: true }]);
  });
  it("keeps the reader's place in the list as the page lets go of the row open, and j and k go on from there", async () => {
    const rows = holding(0, 100, 0, 4000, { folder: "Lists" });
    const opened = rows[10]!;
    the.route = { source: lists, opened: message(opened) };
    const r = await open();
    expect(r.result.place).toEqual({ at: 10, of: 4000 });
    holding(300, 100, 320, 4000, { folder: "Lists" });             // scrolled on: the page let go of it
    await r.rerender(undefined);
    expect(r.result.openRow).toBe(opened);
    expect(r.result.place).toEqual({ at: 10, of: 4000 });
    const next = row(9011, { at: 11, folder: "Lists" });
    the.rowAt.mockResolvedValue(next);
    await act(async () => r.result.move(1));
    expect(the.rowAt).toHaveBeenCalledWith(11);
    expect(wentTo()).toEqual([{ source: lists, opened: message(next), replace: true }]);
  });
  it("opens nothing it went to show once something else is open", async () => {
    const rows = holding(0, 100, 0, 4000, { folder: "Lists" });
    the.route = { source: lists, opened: message(rows[99]!) };
    let answer: (r: Row) => void = () => undefined;
    the.rowAt.mockReturnValue(new Promise((done) => { answer = done; }));
    (await open()).result.move(1);
    expect(the.rowAt).toHaveBeenCalledWith(100);
    the.route = { source: lists, opened: message(rows[3]!) };
    await act(async () => answer(row(9100, { at: 100, folder: "Lists" })));
    expect(wentTo()).toEqual([]);
  });
  it("forgets the row open once it has left the list, rather than keeping a place it no longer has", async () => {
    const rows = holding(0, 100, 0, 4000, { folder: "Lists" });
    the.route = { source: lists, opened: message(rows[10]!) };
    const r = await open();
    the.pages = listing(...rows.filter((x) => x !== rows[10]));    // where the page holds the list, it isn't
    await r.rerender(undefined);
    expect(r.result.openRow).toBeUndefined();
    expect(r.result.place).toBeNull();
  });
  it("files marked rows the page has let go of, as they were when marked", async () => {
    holding(100, 50, 110, 4000);
    const far = row(1, { at: 0 });
    const { marked } = await import("./actions");
    marked.set([far, row(101)]);
    const m = (await open()).result;
    expect(m.markedRows.map((r) => r.key)).toEqual([101, 1]);
    m.bulk("archive");
    expect((verbs.bulk!.mock.calls[0]![2] as Row[]).map((r) => r.key)).toEqual([101, 1]);
    the.gone = new Set([far.id]);                 // on its way out, whichever verb took it
    expect((await open()).result.markedRows.map((r) => r.key)).toEqual([101]);
  });
  it("acts on no marked row missing from where the page holds the list, which has left it", async () => {
    holding(100, 50, 110, 4000);
    const { marked } = await import("./actions");
    marked.set([row(9000, { at: 120 }), row(101)]);
    const m = (await open()).result;
    expect(m.markedRows.map((r) => r.key)).toEqual([101]);
    expect([...m.marks]).toEqual([row(101).id]);
  });
  it("still acts on a marked conversation missing from there: mail may take it up to the list's top, which isn't held", async () => {
    holding(50, 100, 60, 4000);
    const { marked } = await import("./actions");
    marked.set([row(9000, { at: 70, threadId: "t1", count: 2 })]);
    const r = await open();
    expect([...r.result.marks]).toEqual([row(9000).id]);
    holding(0, 100, 0, 4000);                     // the top held, it isn't there: it has left
    await r.rerender(undefined);
    expect(r.result.markedRows).toEqual([]);
  });
  it("stays on a draft the page let go of as the list scrolled on, which isn't gone", async () => {
    the.folders = { folders: [{ name: "Drafts", role: "drafts" }] };
    holding(300, 150, 320, 4000, { folder: "Drafts" });
    the.route = { source: { kind: "folder", account: A, folder: "Drafts" }, opened: { kind: "message", key: 4, folder: "Drafts", uid: 40 } };
    await open();
    expect(the.go).not.toHaveBeenCalled();
  });
  it("stays on the oldest draft as another leaves a list scrolled back to its top", async () => {
    the.folders = { folders: [{ name: "Drafts", role: "drafts" }] };
    holding(50, 71, 110, 121, { folder: "Drafts" });
    the.route = { source: { kind: "folder", account: A, folder: "Drafts" }, opened: message(row(121, { folder: "Drafts" })) };
    const { rerender } = await open();
    holding(0, 100, 0, 120, { folder: "Drafts" });
    await rerender(undefined);
    expect(the.go).not.toHaveBeenCalled();
  });
  it("moves off a draft saved again under the composer, and off it again where Back comes back to it", async () => {
    const drafts: ListSource = { kind: "folder", account: A, folder: "Drafts" }, old = row(1, { folder: "Drafts" }), saved = row(2, { folder: "Drafts" });
    the.folders = { folders: [{ name: "Drafts", role: "drafts" }] };
    holding(0, 1, 0, 1, { folder: "Drafts" });
    the.route = { source: drafts, opened: message(old) };
    const m = await open();
    the.pages = listing({ ...saved, at: 0 });
    await m.rerender(undefined);
    the.route = { source: drafts, opened: message(saved) };
    await m.rerender(undefined);
    the.route = { source: drafts, opened: message(old) };          // the composer closed, which gives its entry back
    await m.rerender(undefined);
    expect(wentTo().map((r) => r.opened)).toEqual([message(saved), message(saved)]);
  });
  it("moves off the last draft of the list once it is thrown away", async () => {
    the.folders = { folders: [{ name: "Drafts", role: "drafts" }] };
    holding(0, 1, 0, 1, { folder: "Drafts" });
    the.route = { source: { kind: "folder", account: A, folder: "Drafts" }, opened: message(row(1, { folder: "Drafts" })) };
    const { rerender } = await open();
    holding(0, 0, 0, 0, { folder: "Drafts" });
    await rerender(undefined);
    expect(wentTo()).toEqual([{ source: the.route.source, opened: null, replace: true, unasked: true }]);
  });
});
