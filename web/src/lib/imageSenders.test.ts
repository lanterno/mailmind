import { describe, expect, it } from "vitest";
import { alwaysShows, senderKey, withSaid, type Said } from "./imageSenders";

const LOOM = "news@loom.example.test";
const none: Said = new Map();

describe("a sender whose images always show", () => {
  it("is named as the server keeps an address: trimmed, in lowercase, and only an address", () => {
    expect(senderKey("  News@Loom.Example.TEST ")).toBe(LOOM);
    expect(senderKey("loom.example.test")).toBeNull();
    expect(senderKey("")).toBeNull();
    expect(senderKey(null)).toBeNull();
    expect(senderKey(undefined)).toBeNull();
  });

  it("is what the server said as the message opened until a person says otherwise in this page", () => {
    expect(alwaysShows(none, LOOM, true)).toBe(true);
    expect(alwaysShows(none, LOOM, false)).toBe(false);
    expect(alwaysShows(new Map([[LOOM, true]]), "NEWS@loom.example.test", false)).toBe(true);
    expect(alwaysShows(new Map([[LOOM, false]]), LOOM, true)).toBe(false);
    expect(alwaysShows(new Map([["lin@example.test", true]]), LOOM, false)).toBe(false);
  });

  it("never is for a message with no sender", () => {
    expect(alwaysShows(new Map([[LOOM, true]]), null, true)).toBe(false);
    expect(alwaysShows(none, "", true)).toBe(false);
  });

  it("keeps what the server answered, under its address and the one asked, and leaves what was said before", () => {
    const before: Said = new Map([["lin@example.test", true]]);
    const after = withSaid(before, { address: LOOM, allow: true }, " News@Loom.Example.TEST");
    expect([...after]).toEqual([["lin@example.test", true], [LOOM, true]]);
    expect([...before]).toEqual([["lin@example.test", true]]);
    expect(withSaid(after, { address: LOOM, allow: false }, LOOM).get(LOOM)).toBe(false);
  });
});
