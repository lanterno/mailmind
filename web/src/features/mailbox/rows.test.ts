import { describe, expect, it } from "vitest";
import { mineSet } from "../../lib/mine";
import type { MessageRow } from "../../lib/contract";
import { filedWords, folderTitle, fromView, inDaySections, inTab, labelQuery, roleLabel, sameRow, whoOf, type Row } from "./rows";

// A held list's row, as the core's contract says one.
const viewRow = (o: Partial<MessageRow> = {}): MessageRow => ({
  key: 1, account: "a@example.test", folder: "INBOX", uid: 1, sender: "Bo", sender_address: "bo@example.test",
  sent_to: [{ name: "Ada Park", address: "a@example.test" }], sent_to_more: 0, subject: "Hi", snippet: "s", date: 0, when: "Mon",
  unread: true, flagged: false, attachment: false, junk: false, thread: "t1", count: 1, thread_count: 1, whole: false,
  needs_you: false, reply_worthy: false, action: "", summary: "", bucket: "PERSONAL", ...o,
});
const row = (o: Partial<Row> = {}): Row => ({ ...fromView(viewRow(), 0), ...o });

describe("a row", () => {
  it("says its own account, and is named by its copy", () => {
    expect(fromView(viewRow(), 0)).toMatchObject({ id: "1:1:INBOX", key: 1, account: "a@example.test", folder: "INBOX", uid: 1, count: 1, action: "", ts: null });
    expect(fromView(viewRow({ account: "b@example.test", folder: "Later" }), 0)).toMatchObject({ id: "1:1:Later", account: "b@example.test", folder: "Later" });
    expect(fromView(viewRow({ uid: 2 }), 0).id).not.toBe(fromView(viewRow(), 0).id);
  });
  it("says what its list says in place of when it came, as a view that isn't a folder says it", () => {
    expect(fromView(viewRow({ when: "Sent 3d ago · no reply" }), 0).when).toBe("Sent 3d ago · no reply");
  });
  it("comes from a held list's view as the core's own row, at its place", () => {
    // Its date is noon on 2026-11-01, UTC: that day in the zones the tests run in, which Paper Trail sorts it by.
    const sent: MessageRow = {
      key: 4, account: "a@example.test", folder: "INBOX", uid: 40, sender: "Bo", sender_address: "bo@example.test",
      sent_to: [{ name: "Ada Park", address: "a@example.test" }, { name: null, address: "lin@example.test" }], sent_to_more: 3,
      subject: "Hi", snippet: "s", date: 1_793_534_400, when: "9h ago", unread: true, flagged: true, attachment: true, junk: true,
      thread: "t1", count: 2, thread_count: 5, whole: true, needs_you: true, reply_worthy: true, action: "Reply", summary: "Asks for a reply",
      bucket: "PERSONAL",
    };
    expect(fromView(sent, 120)).toEqual({
      id: "4:40:INBOX", key: 4, uid: 40, account: "a@example.test", folder: "INBOX", fromName: "Bo", fromAddr: "bo@example.test",
      sentTo: [{ name: "Ada Park", addr: "a@example.test" }, { name: null, addr: "lin@example.test" }], sentToMore: 3,
      subject: "Hi", snippet: "s", when: "9h ago", ts: 1_793_534_400, date: "2026-11-01", seen: false, flagged: true, hasAttach: true,
      isJunk: true, replyWorthy: true, bucket: "PERSONAL", threadId: "t1", count: 2, threadCount: 5, whole: true, action: "Reply",
      summary: "Asks for a reply", needsYou: true, at: 120,
    });
    // What the core leaves empty: no subject, no date, no sender at all.
    const bare = fromView({ ...sent, subject: "", date: 0, sender: "", sender_address: "", bucket: null }, 0);
    expect(bare).toMatchObject({ subject: "(no subject)", ts: null, date: "", fromName: null, fromAddr: null, bucket: null, at: 0 });
    expect(inDaySections([bare], "INBOX")).toBe(false);
  });
});

describe("whom a row names", () => {
  const mine = mineSet(["ada@example.test", "ada@work.example.test"]);
  const lin = { name: "Lin Mori", addr: "lin@example.test" }, bea = { name: null, addr: "bea@example.test" };
  const yours = (o: Partial<Row> = {}) => row({ fromName: "Ada Park", fromAddr: "ada@example.test", sentTo: [lin], sentToMore: 0, ...o });

  it("is the sender of mail from someone else, whoever it went to", () => {
    expect(whoOf(row({ sentTo: [lin, bea], sentToMore: 3 }), mine)).toEqual({ name: "Bo", avatarName: "Bo", avatarAddr: "bo@example.test" });
    expect(whoOf(row({ fromName: null }), mine).name).toBe("bo@example.test");
  });
  it("is whom your own mail went to, by first name, and the first of them in the avatar", () => {
    expect(whoOf(yours(), mine)).toEqual({ name: "To Lin", avatarName: "Lin Mori", avatarAddr: "lin@example.test" });
  });
  it("names two and counts the rest, an address where no name was written", () => {
    expect(whoOf(yours({ sentTo: [lin, bea], sentToMore: 2 }), mine).name).toBe("To Lin, bea@example.test +2");
    expect(whoOf(yours({ sentTo: [bea, lin] }), mine).name).toBe("To bea@example.test, Lin");
  });
  it("says an organisation's name whole", () => {
    expect(whoOf(yours({ sentTo: [{ name: "Parcel Service", addr: "help@parcel.example.test" }] }), mine).name).toBe("To Parcel Service");
  });
  it("is yours from any of your accounts, tagged or in capitals", () => {
    for (const fromAddr of ["ada+news@example.test", "Ada@Work.example.test"]) expect(whoOf(yours({ fromAddr }), mine).name).toBe("To Lin");
  });
  it("leaves you out of whom it went to", () => {
    expect(whoOf(yours({ sentTo: [{ name: "Ada", addr: "ADA@example.test" }, lin], sentToMore: 1 }), mine).name).toBe("To Lin +1");
  });
  it("is you where your own went to no one else, or names no one yet", () => {
    expect(whoOf(yours({ sentTo: [{ name: "Ada", addr: "ada+notes@example.test" }] }), mine).name).toBe("Ada Park");
    expect(whoOf(yours({ sentTo: [] }), mine).name).toBe("Ada Park");
  });
  it("is the sender while your addresses aren't known yet", () => {
    expect(whoOf(yours(), new Set()).name).toBe("Ada Park");
  });
  it("comes with a held list's row", () => {
    expect(fromView(viewRow({ sent_to: [{ name: lin.name, address: lin.addr }], sent_to_more: 4 }), 0)).toMatchObject({ sentTo: [lin], sentToMore: 4 });
  });
});

describe("a conversation row", () => {
  it("is the core's to say, whatever the row counts", () => {
    expect(fromView(viewRow({ count: 3, whole: true }), 0).whole).toBe(true);
    expect(fromView(viewRow({ count: 3, whole: false }), 0).whole).toBe(false);     // drafts of one conversation
  });
  it("counts what opening it shows, apart from what filing it takes", () => {
    expect(fromView(viewRow({ count: 2, thread_count: 3 }), 0)).toMatchObject({ count: 2, threadCount: 3 });
  });
});

describe("a row found again as its list changes", () => {
  const a = { id: "1:1:INBOX", threadId: "t1" }, b = { id: "2:2:INBOX", threadId: "t1" };
  it("is its message's, or its conversation's by whichever of its messages shows", () => {
    expect(sameRow(row(a), row({ ...a, seen: true }))).toBe(true);
    expect(sameRow(row({ ...a, whole: true }), row({ ...b, whole: true }))).toBe(true);
    expect(sameRow(row(a), row({ ...b, whole: true }))).toBe(true);
    expect(sameRow(row({ ...b, whole: true }), row(a))).toBe(true);
  });
  it("is no other message's where each has a row of its own, nor another conversation's or account's", () => {
    expect(sameRow(row(a), row(b))).toBe(false);
    expect(sameRow(row({ ...a, whole: true }), row({ ...b, whole: true, threadId: "t2" }))).toBe(false);
    expect(sameRow(row({ ...a, whole: true }), row({ ...b, whole: true, account: "b@example.test" }))).toBe(false);
  });
});

describe("the Inbox's tabs", () => {
  const rows = [row({ id: "1:1:INBOX", key: 1, needsYou: true, seen: true }), row({ id: "2:2:INBOX", key: 2, uid: 2, seen: false }), row({ id: "3:3:INBOX", key: 3, uid: 3, seen: true })];
  it("filters by what each asks", () => {
    expect(inTab(rows, "needs", null).map((r) => r.key)).toEqual([1]);
    expect(inTab(rows, "unread", null).map((r) => r.key)).toEqual([2]);
    expect(inTab(rows, "all", null).map((r) => r.key)).toEqual([1, 2, 3]);
  });
  it("keeps the open message in place", () => {
    expect(inTab(rows, "needs", "3:3:INBOX").map((r) => r.key)).toEqual([1, 3]);
    expect(inTab(rows, "unread", "3:3:INBOX").map((r) => r.key)).toEqual([2, 3]);
  });
  it("keeps only the open copy, not another copy of its message", () => {
    expect(inTab(rows, "needs", "3:3:Archive").map((r) => r.key)).toEqual([1]);
    expect(inTab(rows, "needs", "3:9:INBOX").map((r) => r.key)).toEqual([1]);
  });
});

describe("day sections", () => {
  it("go on a real folder sorted newest first", () => {
    expect(inDaySections([row({ ts: 5 }), row({ ts: 3 })], "INBOX")).toBe(true);
    expect(inDaySections([row({ ts: 3 }), row({ ts: 5 })], "INBOX")).toBe(false);
    expect(inDaySections([row({ ts: 5 }), row({ ts: null })], "INBOX")).toBe(false);
    expect(inDaySections([row({ ts: 5 })], "__waiting__")).toBe(false);
  });
});

describe("a folder's name", () => {
  const folders = [
    { name: "[Gmail]/All Mail", own_name: "All Mail", role: "all", total: 1, unseen: 0, takes_filing: false, changeable: false },
    { name: "Lists", own_name: "Lists", role: "custom", total: 1, unseen: 0, takes_filing: true, changeable: true },
    { name: "Sent Items", own_name: "Sent Items", role: "sent", total: 1, unseen: 0, takes_filing: false, changeable: false },
  ];
  it("is its role's, or its own when it plays none", () => {
    expect(folders.map(roleLabel)).toEqual(["All mail", "Lists", "Sent"]);
  });
  it("titles a virtual folder, and falls back to the name", () => {
    expect(folderTitle("__waiting__", folders)).toBe("Waiting");
    expect(folderTitle("Sent Items", folders)).toBe("Sent");
    expect(folderTitle("Gone", folders)).toBe("Gone");
  });
});

describe("what filing says", () => {
  it("counts a conversation, and what stayed", () => {
    expect(filedWords("Archived", { count: 1, failed: 0 })).toBe("Archived");
    expect(filedWords("Archived", { count: 3, failed: 0 })).toBe("Archived 3 messages");
    expect(filedWords("Archived", { count: 2, failed: 1 })).toBe("Archived 2 of 3 — the rest stayed");
  });
  it("says where it went, when a person picked that", () => {
    expect(filedWords("Moved", { count: 1, failed: 0 }, "Clients")).toBe("Moved to Clients");
    expect(filedWords("Moved", { count: 3, failed: 0 }, "Clients")).toBe("Moved 3 messages to Clients");
    expect(filedWords("Moved", { count: 2, failed: 1 }, "Clients")).toBe("Moved 2 of 3 to Clients — the rest stayed");
  });
});

describe("a label's query", () => {
  it("reads back through the search grammar's quoting", () => {
    expect(labelQuery("Travel")).toBe('label:"Travel"');
    expect(labelQuery("Two words")).toBe('label:"Two words"');
    expect(labelQuery('Say "hi"')).toBe('label:"Say \\"hi\\""');
    expect(labelQuery("back\\slash")).toBe('label:"back\\\\slash"');
  });
});
