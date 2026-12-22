import { describe, expect, it } from "vitest";
import { membersOf, readOn, type ThreadMessage } from "./members";

const says = (key: number, over: Partial<ThreadMessage> = {}): ThreadMessage => ({
  key, folder: "INBOX", uid: key * 10, seen: true, flagged: false, answered: false, draft: false, has_attach: false, is_junk: false, from_name: "Lin",
  from_addr: "lin@example.test", subject: "Lunch", snippet: "", when: "", sent_to: [], sent_to_more: 0, ...over,
});
const keys = (members: { m: ThreadMessage }[]) => members.map((x) => x.m.key);

describe("a conversation's messages", () => {
  it("keep their names wherever they are filed, and two that share a key each have one", () => {
    const before = membersOf([says(1), says(2), says(2, { uid: 21 })]);
    expect(before.map((x) => x.name)).toEqual(["1:0", "2:0", "2:1"]);
    expect(membersOf([says(1, { folder: "Archive", uid: 7 })])[0]!.name).toBe("1:0");
  });
  it("holds each copy once", () => {
    expect(keys(membersOf([says(1), says(1), says(2)]))).toEqual([1, 2]);
  });
});

describe("a conversation read again", () => {
  const was = membersOf([says(1), says(2, { folder: "Sent" }), says(3)]);
  it("keeps the message opened that the server has no more, where it stood", () => {
    const now = membersOf([says(2, { folder: "Sent" })]);
    expect(keys(readOn(was, now, (x) => x.m.key === 3))).toEqual([2, 3]);
    expect(keys(readOn(was, now, (x) => x.m.key === 1))).toEqual([1, 2]);
    expect(keys(readOn(was, now, () => false))).toEqual([2]);
    expect(readOn(was, now, (x) => x.m.key === 3).map((x) => Boolean(x.gone))).toEqual([false, true]);
  });
  it("puts what came under the messages kept", () => {
    expect(keys(readOn(was, membersOf([says(2), says(4)]), () => true))).toEqual([1, 2, 3, 4]);
  });
  it("shows a message as it is now, once, when it comes back filed elsewhere", () => {
    const kept = readOn(was, membersOf([says(2)]), (x) => x.m.key === 3);
    const back = readOn(kept, membersOf([says(1), says(2), says(3, { folder: "Archive", uid: 9 })]), () => true);
    expect(back.map((x) => [x.m.key, x.m.folder, Boolean(x.gone)])).toEqual([[1, "INBOX", false], [2, "INBOX", false], [3, "Archive", false]]);
  });
  it("stays whole where the server has nothing of it left", () => {
    expect(readOn(was, [], () => false)).toEqual(was.map((x) => ({ ...x, gone: true })));
  });
});
