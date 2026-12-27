import { describe, expect, it } from "vitest";
import { inRange } from "./frameFont";

describe("the font files a mail's letters need", () => {
  const latin = "U+0000-00FF, U+0131, U+2000-206F", cyrillic = "U+0301,U+0400-045F";
  it("are those whose range holds one of its letters", () => {
    expect(inRange(latin, "Hi Ada")).toBe(true);
    expect(inRange(cyrillic, "Hi Ada")).toBe(false);
    expect(inRange(cyrillic, "Привет")).toBe(true);
  });
  it("reads a range of one letter, and one past the first plane", () => {
    expect(inRange("U+0131", "\u0131")).toBe(true);
    expect(inRange("U+1F600-1F64F", "ok 😀")).toBe(true);
    expect(inRange(latin, "日本")).toBe(false);
  });
});
