import { describe, expect, it } from "vitest";
import { alone, conversationOf, copyFromId, copyId, copyQuery, sameCopy } from "./copy";

describe("a copy's id", () => {
  it.each([
    { key: 7, folder: "INBOX", uid: 3 },
    { key: 7, folder: "Lists:Yarn & Wool", uid: 3 },
    { key: 12, folder: "a:1:b", uid: 4000000000 },
  ])("gives back the copy it was made of: %o", (c) => expect(copyFromId(copyId(c))).toEqual(c));
  it("differs for two copies of one key in one folder", () => {
    expect(copyId({ key: 7, folder: "INBOX", uid: 3 })).not.toBe(copyId({ key: 7, folder: "INBOX", uid: 4 }));
  });
});

describe("the same copy", () => {
  it("is the same key, folder and uid", () => {
    expect(sameCopy({ key: 7, folder: "INBOX", uid: 3 }, { key: 7, folder: "INBOX", uid: 3 })).toBe(true);
    expect(sameCopy({ key: 7, folder: "INBOX", uid: 3 }, { key: 7, folder: "INBOX", uid: 4 })).toBe(false);
    expect(sameCopy({ key: 7, folder: "INBOX", uid: 3 }, { key: 7, folder: "Archive", uid: 3 })).toBe(false);
    expect(sameCopy({ key: 7, folder: "INBOX", uid: 3 }, null)).toBe(false);
  });
});

describe("a copy in a query", () => {
  it("names its key, folder and uid", () => {
    expect(copyQuery({ key: 7, folder: "Lists/Yarn & Wool", uid: 3 })).toBe("key=7&folder=Lists%2FYarn%20%26%20Wool&uid=3");
  });
});

describe("the name a command has for a row", () => {
  const row = { key: 7, folder: "INBOX", uid: 3, subject: "more than a copy" };
  it("is its message's copy alone, or the conversation it stands for by that copy, and nothing else of the row", () => {
    expect(alone(row)).toEqual({ copy: { key: 7, folder: "INBOX", uid: 3 } });
    expect(conversationOf(row, "ada@example.test", "t1")).toEqual(
      { copy: { key: 7, folder: "INBOX", uid: 3 }, conversation: { account: "ada@example.test", thread_id: "t1" } });
  });
});
