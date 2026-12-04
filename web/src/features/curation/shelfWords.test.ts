import { describe, expect, it } from "vitest";
import { goingWords, hoursOf, inUnits, lifeWords, moreWords, unreadWords } from "./shelfWords";

describe("a shelf life in words", () => {
  it("is said in days when it comes to whole days, and in hours otherwise", () => {
    expect(lifeWords(1)).toBe("1 hour");
    expect(lifeWords(36)).toBe("36 hours");
    expect(lifeWords(24)).toBe("1 day");
    expect(lifeWords(720)).toBe("30 days");
  });
  it("opens the form as it is said", () => {
    expect(inUnits(48)).toEqual({ amount: "2", unit: "days" });
    expect(inUnits(36)).toEqual({ amount: "36", unit: "hours" });
  });
});

describe("the hours a typed amount comes to", () => {
  it("counts days as 24 hours each", () => {
    expect(hoursOf("3", "days")).toBe(72);
    expect(hoursOf(" 12 ", "hours")).toBe(12);
    expect(hoursOf("1.5", "days")).toBe(36);
  });
  it("is none for what is no whole number of hours", () => {
    for (const typed of ["", "soon", "1.5", "1e3", "7 days", "0x10"]) expect(hoursOf(typed, "hours")).toBeNull();
    expect(hoursOf("0.3", "days")).toBeNull();
    expect(hoursOf("99999999999999999999", "days")).toBeNull();
  });
  it("leaves it to the server to say that none or less is no shelf life", () => {
    expect(hoursOf("0", "days")).toBe(0);
    expect(hoursOf("-2", "hours")).toBe(-2);
  });
  it("reads back what the form opens with", () => {
    for (const hours of [1, 24, 36, 720]) {
      const { amount, unit } = inUnits(hours);
      expect(hoursOf(amount, unit)).toBe(hours);
    }
  });
});

describe("what a preview says", () => {
  it("says how much of the Inbox goes, and when", () => {
    expect(goingWords(1)).toBe("1 message in your Inbox is older than that, and goes to Trash the next time MailMind checks.");
    expect(goingWords(12)).toBe("12 messages in your Inbox are older than that, and go to Trash the next time MailMind checks.");
  });
  it("says so when nothing is that old yet", () => {
    expect(goingWords(0)).toBe("Nothing in your Inbox is that old yet, so nothing goes for now.");
  });
  it("counts what it doesn't name", () => {
    expect(moreWords(12, 5)).toBe("and 7 more");
    expect(moreWords(5, 5)).toBe("");
    expect(moreWords(0, 0)).toBe("");
  });
  it("names the accounts it couldn't look at, and says there may be more", () => {
    expect(unreadWords([])).toBe("");
    expect(unreadWords(["Ada"])).toBe("Couldn’t look at Ada, so there may be more. Try again in a moment.");
    expect(unreadWords(["Ada", "Bea"])).toContain("Couldn’t look at Ada and Bea,");
    expect(unreadWords(["Ada", "Bea", "Cy"])).toContain("Couldn’t look at Ada, Bea and Cy,");
  });
});
