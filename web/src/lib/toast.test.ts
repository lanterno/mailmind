import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createFloat, SAYS_MS } from "./toast";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

it("stands until the next is shown, which goes by itself", () => {
  const float = createFloat(SAYS_MS);
  float.show("Archived");
  float.stands("Undoing…");
  vi.advanceTimersByTime(10 * SAYS_MS);
  expect(float.shown.get()).toMatchObject({ words: "Undoing…" });
  expect(float.shown.get()?.over).toBeUndefined();
  float.show("Archived undone");
  vi.advanceTimersByTime(SAYS_MS);
  expect(float.shown.get()).toMatchObject({ words: "Archived undone", over: true });
});
