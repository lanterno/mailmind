import { describe, expect, it } from "vitest";
import { mineSet } from "../../lib/mine";
import { originOf, peopleIn, replyLine, saidWhen, toWhom } from "./words";

const mine = mineSet(["ada@example.test"]);

describe("whom a message is to", () => {
  it("is you, alone or among others", () => {
    expect(toWhom("Ada Park <ada@example.test>", mine)).toBe("to you");
    expect(toWhom("lin@example.test, Ada <ada+list@example.test>, Bo <bo@example.test>", mine)).toBe("to you and 2 more");
    expect(toWhom("", mine)).toBe("to you");
  });
  it("is the first one named where you aren't, a comma in a name kept in it", () => {
    expect(toWhom('"Mori, Lin" <lin@example.test>, bo@example.test', mine)).toBe("to Mori, Lin and 1 more");
    expect(toWhom("<bo@example.test>", mine)).toBe("to bo@example.test");
  });
  it("names one of yours in a draft, and no one while it goes to no one", () => {
    expect(toWhom("ada@example.test", mine, true)).toBe("to ada@example.test");
    expect(toWhom("", mine, true)).toBe("");
  });
});

describe("the line a reply starts from", () => {
  it("names who wrote, a person by their first name and an organisation whole", () => {
    expect(replyLine({ name: "Lin Mori", addr: "lin@example.test" }, [], mine)).toBe("Reply to Lin…");
    expect(replyLine({ name: "Parcel Service", addr: "news@parcel.example.test" }, [], mine)).toBe("Reply to Parcel Service…");
    expect(replyLine({ name: "", addr: "bo@example.test" }, [], mine)).toBe("Reply to bo@example.test…");
  });
  it("follows up your own mail with whom it went to, not you", () => {
    expect(replyLine({ name: "Ada", addr: "Ada@example.test" }, peopleIn("ada@example.test, Lin Mori <lin@example.test>"), mine)).toBe("Follow up with Lin…");
    expect(replyLine({ name: "Ada", addr: "ada@example.test" }, [], mine)).toBe("Reply…");
  });
});

describe("when a message came", () => {
  const now = new Date(2026, 11, 27);
  it("is the reader's own day and clock, with the year when it isn't this one", () => {
    expect(saidWhen(new Date(2026, 11, 26, 13, 37).toUTCString(), now, "en-GB")).toMatch(/^Sat,? 26 Dec,? 13:37$/);
    expect(saidWhen(new Date(2024, 2, 5, 9, 5).toUTCString(), now, "en-GB")).toMatch(/2024.* 0?9:05$/);
  });
  it("is as the header wrote it where that is no date", () => expect(saidWhen("sometime", now)).toBe("sometime"));
});

describe("where a mail is from", () => {
  it("is its domain, with how much came from them once more than one has", () => {
    expect(originOf("Lin@Example.test", { count: 3, replied: 1, first_ago: "6d" })).toEqual({ domain: "example.test", place: null, known: "3 messages, the first 6d ago" });
    expect(originOf("lin@example.test", { count: 1, replied: 0, first_ago: null })).toEqual({ domain: "example.test", place: "External", known: null });
    expect(originOf("lin@example.test", null)).toEqual({ domain: "example.test", place: "External", known: null });
  });
  it("is internal once your mail server confirms your own domain, and a stranger's until then, whatever came before", () => {
    const often = { count: 40, replied: 9, first_ago: "2y" };
    expect(originOf("lin@example.test", often, "confirmed")).toEqual({ domain: "example.test", place: "Internal", known: null });
    expect(originOf("lin@example.test", often, "unconfirmed")).toEqual({ domain: "example.test", place: "External", known: null });
  });
  it("is nowhere with no address", () => {
    expect(originOf("", null)).toBeNull();
    expect(originOf("undisclosed", null)).toBeNull();
  });
});
