import { describe, expect, it } from "vitest";
import { onScreen } from "./onScreen";

// Rows drawn from place `first`, `n` of them, each 50 tall, the first's top at `top`.
const drawn = (first: number, n: number, top: number) =>
  Array.from({ length: n }, (_, i) => ({ at: first + i, top: top + i * 50, bottom: top + (i + 1) * 50 }));

describe("the rows on screen", () => {
  it("are the drawn rows the screen crosses", () => {
    expect(onScreen(drawn(100, 100, -1000), { top: 0, bottom: 400 }, -6000, 50, 5000)).toEqual({ first: 120, count: 8 });
  });
  it("count a row the screen only partly shows", () => {
    expect(onScreen(drawn(100, 100, -1025), { top: 0, bottom: 400 }, -6025, 50, 5000)).toEqual({ first: 120, count: 9 });
  });
  it("are reckoned from where the list starts when the screen is above every row drawn", () => {
    expect(onScreen(drawn(1000, 100, 50_000), { top: 0, bottom: 400 }, -10_000, 50, 5000)).toEqual({ first: 200, count: 9 });
  });
  it("are reckoned on from the last row drawn when the screen is past it", () => {
    expect(onScreen(drawn(100, 100, -10_000), { top: 0, bottom: 400 }, -15_000, 50, 5000)).toEqual({ first: 300, count: 9 });
  });
  it("go on past the last row drawn when the screen shows its end and more", () => {
    expect(onScreen(drawn(100, 10, -200), { top: 0, bottom: 400 }, -5200, 50, 5000)).toEqual({ first: 104, count: 8 });
  });
  it("are reckoned with no row drawn yet", () => {
    expect(onScreen([], { top: 0, bottom: 400 }, -1000, 50, 5000)).toEqual({ first: 20, count: 9 });
  });
  it("start at the list's first row with the screen above it, as over the brief", () => {
    expect(onScreen(drawn(0, 100, 300), { top: 0, bottom: 400 }, 300, 50, 5000)).toEqual({ first: 0, count: 2 });
  });
  it("stay within the list's ends", () => {
    expect(onScreen(drawn(4900, 100, -100_000), { top: 0, bottom: 400 }, -345_000, 50, 5000)).toEqual({ first: 4999, count: 1 });
    expect(onScreen([], { top: 0, bottom: 400 }, 1000, 50, 5000)).toEqual({ first: 0, count: 9 });
  });
  it("are none of a list with no rows", () => {
    expect(onScreen([], { top: 0, bottom: 400 }, 0, 50, 0)).toBeNull();
  });
});
