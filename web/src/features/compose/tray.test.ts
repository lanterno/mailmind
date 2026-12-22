import { describe, expect, it } from "vitest";
import { ApiError } from "../../lib/api/client";
import { draftWhy, givenBackWords, heldWhy, refusedWords } from "./tray";

const draft = { kept: false, discarding: false, attempts: 0 };
const held = { state: "queued", error: null, attempts: 0 };

describe("the tray's drafts", () => {
  it("says a draft saved read-only is kept on this Mac, read only on or off, since only a save sends it", () => {
    expect(draftWhy({ ...draft, kept: true }, true)).toBe("Kept on this Mac");
    expect(draftWhy({ ...draft, kept: true }, false)).toBe("Kept on this Mac");
    expect(draftWhy({ ...draft, kept: true, attempts: 2 }, false)).toBe("Kept on this Mac");
  });
  it("says one a full run queued earlier waits for the next, read only", () => {
    expect(draftWhy(draft, true)).toBe("reaches the server on a full run");
    expect(draftWhy({ ...draft, discarding: true }, true)).toBe("leaves the server on a full run");
  });
  it("says one on its way goes once its server is back, or how often it was tried", () => {
    expect(draftWhy(draft, false)).toBe("reaches the server once it’s back");
    expect(draftWhy({ ...draft, attempts: 3 }, false)).toBe("tried 3×, trying again");
  });
});

describe("the tray's changes waiting", () => {
  it("says what a full run queued earlier waits for the next, read only", () => {
    expect(heldWhy(held, true)).toBe("waits for a full run");
  });
  it("says when one goes, or why it is stuck", () => {
    expect(heldWhy(held, false)).toBe("once the server is back");
    expect(heldWhy({ ...held, attempts: 2 }, false)).toBe("tried 2×, trying again");
    expect(heldWhy({ ...held, state: "error", error: "refused" }, true)).toBe("the server refused it");
    expect(heldWhy({ ...held, state: "error", error: "folder_gone" }, false)).toBe("its folder was deleted or renamed in another app");
    expect(heldWhy({ ...held, state: "error", error: "something else" }, false)).toBe("couldn’t reach the server");
  });
});

describe("a Retry or a Discard the core refuses", () => {
  it("says it is being tried now, or has settled", () => {
    const busy = new ApiError(409, { type: "/problems/busy", busy: true });
    expect(refusedWords("discard", busy)).toBe("It’s being tried now. Try again in a moment");
    expect(refusedWords("retry", new ApiError(404, { type: "/problems/not-found" }))).toBe("It has already settled");
  });
  it("says why it couldn't where the core does, and never that a change still waiting has settled", () => {
    const why = "the change may have reached the server, which couldn’t put it back now";
    for (const [status, type] of [[502, "/problems/unreachable"], [409, "/problems/conflict"]] as const) {
      expect(refusedWords("discard", new ApiError(status, { type, detail: why }))).toBe(`Couldn’t discard it: ${why}`);
    }
    expect(refusedWords("retry", new ApiError(500, {}))).toBe("Couldn’t retry it");
    expect(refusedWords("discard", new TypeError("Failed to fetch"))).toBe("Couldn’t discard it");
  });
});

describe("a change given back after its answer", () => {
  it("says what it couldn't do, in the tray's words for why", () => {
    expect(givenBackWords({ op: "archive", why: "refused" })).toBe("Couldn’t archive — the server refused it");
    expect(givenBackWords({ op: "trash", why: "account removed" })).toBe("Couldn’t delete — its account is gone");
    expect(givenBackWords({ op: "move", why: "folder_gone" })).toBe("Couldn’t move — its folder was deleted or renamed in another app");
    expect(givenBackWords({ op: "flag", why: "Timeout" })).toBe("Couldn’t change a flag — couldn’t reach the server");
    expect(givenBackWords({})).toBe("Couldn’t make a change — couldn’t reach the server");
  });
});
