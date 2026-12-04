// A sender's shelf life in plain words: how long its mail stays in the Inbox, and what a preview found the next round would take.
// The form counts in hours or days; the server keeps hours, and says what is no shelf life.

/** What the form counts a shelf life in: the page's own choice of how to show the server's hours. */
export type Unit = "hours" | "days";
const HOURS_IN: Record<Unit, number> = { hours: 1, days: 24 };

const counted = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** How long a shelf life of `hours` is: in days when it comes to whole days. */
export const lifeWords = (hours: number) => (hours % 24 === 0 ? counted(hours / 24, "day") : counted(hours, "hour"));

/** What the form opens with for a shelf life of `hours`: whole days as days, anything else as hours. */
export const inUnits = (hours: number): { amount: string; unit: Unit } =>
  (hours % 24 === 0 ? { amount: String(hours / 24), unit: "days" } : { amount: String(hours), unit: "hours" });

/** The hours a typed amount comes to, or null for what is no whole number of hours. Whether that many may be a shelf life is the
 * server's to say. */
export function hoursOf(amount: string, unit: Unit): number | null {
  const typed = amount.trim();
  if (!/^-?\d+(\.\d+)?$/.test(typed)) return null;
  const hours = Number(typed) * HOURS_IN[unit];
  return Number.isSafeInteger(hours) ? hours : null;
}

/** What a preview found, before the person says yes: how much of the Inbox the next round would send to Trash. */
export const goingWords = (count: number) =>
  (count === 0
    ? "Nothing in your Inbox is that old yet, so nothing goes for now."
    : `${counted(count, "message")} in your Inbox ${count === 1 ? "is" : "are"} older than that, and ${count === 1 ? "goes" : "go"} to Trash the next time MailMind checks.`);

/** How many more would go than the preview names, or nothing to say. */
export const moreWords = (count: number, named: number) => (count > named ? `and ${count - named} more` : "");

/** The accounts a preview couldn't look at, by the names the page shows them under, or nothing to say. */
export function unreadWords(names: string[]): string {
  if (!names.length) return "";
  const listed = names.length === 1 ? names[0]! : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]!}`;
  return `Couldn’t look at ${listed}, so there may be more. Try again in a moment.`;
}
