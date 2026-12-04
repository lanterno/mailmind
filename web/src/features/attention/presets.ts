// The server's snooze presets, in the menu's order and words, as they stand at a moment. Later today is three hours
// on, on the hour, unless that runs past midnight (from 21:00), when the server snoozes to 8 the next morning instead,
// as no one wants waking at two: the menu says so then.
import type { SnoozePreset } from "../../lib/api/types";
import { entries } from "../../lib/entries";

// Whether Later today snoozes to the next morning at `now`, by the clocks here, as the server reads them.
export function laterTodayIsTomorrow(now: Date): boolean {
  return new Date(now.getTime() + 3 * 3600 * 1000).toDateString() !== now.toDateString();
}

export const snoozePresets = (now: Date) =>
  entries<SnoozePreset, string>({
    later_today: laterTodayIsTomorrow(now) ? "Tomorrow morning" : "Later today",
    tomorrow: "Tomorrow 8am",
    weekend: "This weekend",
    next_week: "Next week",
  });

// A local calendar day as a number, so two dates' difference counts days whatever the clocks did between them.
const dayOf = (d: Date) => Math.round(new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 86_400_000);

// When a preset wakes (`until`, seconds, as the server works it out), short and on this computer's clock, as the menu says
// beneath each: "Today, 15:00", "Tomorrow, 8:00", a day of the coming week ("Sat, 8:00"), and past that its date too ("Mon 9
// Nov, 8:00"), so a week on from today isn't taken for today. `locale` is the browser's unless a test names one.
export function wakeWords(until: number, now: Date, locale?: string): string {
  const d = new Date(until * 1000);
  const time = d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  const days = dayOf(d) - dayOf(now);
  if (days === 0) return `Today, ${time}`;
  if (days === 1) return `Tomorrow, ${time}`;
  const day = d.toLocaleDateString(locale, days > 1 && days < 7 ? { weekday: "short" } : { weekday: "short", day: "numeric", month: "short" });
  return `${day}, ${time}`;
}
