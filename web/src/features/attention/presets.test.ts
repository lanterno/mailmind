import { describe, expect, it } from "vitest";
import { laterTodayIsTomorrow, snoozePresets, wakeWords } from "./presets";

// Local times, as the menu reads the clock: 20 November 2026 at `hour`:`minute`.
const at = (hour: number, minute = 0) => new Date(2026, 10, 20, hour, minute);

describe("the snooze presets", () => {
  it("say Later today while three hours on is still today", () => {
    expect(laterTodayIsTomorrow(at(20, 59))).toBe(false);
    expect(snoozePresets(at(9)).map(([, words]) => words)).toEqual(["Later today", "Tomorrow 8am", "This weekend", "Next week"]);
    expect(snoozePresets(at(0, 30))[0]).toEqual(["later_today", "Later today"]);
  });

  it("say what Later today does once it runs past midnight, as the server snoozes it to the next morning", () => {
    expect(laterTodayIsTomorrow(at(21))).toBe(true);
    expect(snoozePresets(at(21))[0]).toEqual(["later_today", "Tomorrow morning"]);
    expect(snoozePresets(at(23, 30))[0]).toEqual(["later_today", "Tomorrow morning"]);
  });

  it("keep their order, so each digit picks the same preset all day", () => {
    expect(snoozePresets(at(22)).map(([preset]) => preset)).toEqual(["later_today", "tomorrow", "weekend", "next_week"]);
  });
});

describe("when a preset wakes, beneath it", () => {
  const seconds = (d: Date) => d.getTime() / 1000;
  const friday = at(12);                 // 20 November 2026 is a Friday, at noon
  const on = (day: number, hour: number) => seconds(new Date(2026, 10, day, hour, 0));

  it("says today and tomorrow by name, with the time on this computer's clock", () => {
    expect(wakeWords(on(20, 15), friday, "en-GB")).toBe("Today, 15:00");
    expect(wakeWords(on(21, 8), friday, "en-GB")).toBe("Tomorrow, 8:00");
    expect(wakeWords(on(21, 8), at(23, 59), "en-GB")).toBe("Tomorrow, 8:00");
    expect(wakeWords(on(21, 8), friday, "en-US")).toBe("Tomorrow, 8:00 AM");
  });

  it("says a day of the coming week by its name, and one a week on with its date, so it isn't taken for today", () => {
    expect(wakeWords(on(22, 8), friday, "en-GB")).toBe("Sun, 8:00");
    expect(wakeWords(on(26, 8), friday, "en-GB")).toBe("Thu, 8:00");
    expect(wakeWords(on(27, 8), friday, "en-GB")).toBe("Fri 27 Nov, 8:00");
  });

  it("counts days on the wall clock, across a change of the clocks", () => {
    // 2026's clocks go back on 25 October in Europe and 1 November in the US: a day of 25 hours is still one day.
    expect(wakeWords(seconds(new Date(2026, 10, 2, 8)), new Date(2026, 10, 1, 0, 30), "en-GB")).toBe("Tomorrow, 8:00");
    expect(wakeWords(seconds(new Date(2026, 9, 26, 8)), new Date(2026, 9, 25, 0, 30), "en-GB")).toBe("Tomorrow, 8:00");
  });
});
