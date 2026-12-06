// The install's admin page, as words and numbers: who the directory lists and how each stands, and what the admin types
// read back as what the routes take. The limits it holds the admin to are the server's own (limits.gen.ts), which the
// server holds them to again.
import { useQuery } from "@tanstack/react-query";
import { ApiError, get } from "../../lib/api/client";
import { LIMITS } from "../../lib/api/limits.gen";
import { inWebmail, type Shell } from "../../lib/api/shell";
import type { GetAnswers } from "../../lib/api/types";
import { createStore } from "../../lib/store";
import { fileSize } from "../../lib/text";

export type People = GetAnswers["/api/admin/people"];
export type Person = People["people"][number];

export const adminOpen = createStore(false);

export const adminQuery = { queryKey: ["admin", "people"], queryFn: () => get("/api/admin/people") };

// The install's people, asked only in the webmail and not again on a refusal: anyone but an admin is answered 403, and
// the page offers nothing of the admin's to them. A listing the route answered is the only sign that the page is the
// admin's: undefined on the desktop, while it comes, and once the route refuses with a 403, as it does when the role is
// gone. Any other failure (a 503 while the directory can't be reached, a network blip) keeps the last listing, so an
// open dialog and what was typed in it stay.
export function useAdminPeople(shell: Shell | undefined): People | undefined {
  const asked = useQuery({ ...adminQuery, enabled: inWebmail(shell), retry: false });
  const refused = asked.error instanceof ApiError && asked.error.status === 403;
  return inWebmail(shell) && !refused ? asked.data : undefined;
}

// Dollars as a person reads them: whole ones bare, and cents only where there are some.
export function dollars(n: number): string {
  return Number.isInteger(n) ? `$${n}` : `$${n.toFixed(2)}`;
}

// The room a person's mail has left, or that it has no limit of its own.
export function roomLeft(p: Pick<Person, "used_bytes" | "quota_bytes">): string {
  const used = fileSize(p.used_bytes) || "0 B";
  if (p.quota_bytes === null) return `No limit (${used} used)`;
  const left = Math.max(0, p.quota_bytes - p.used_bytes);
  return `${fileSize(left) || "0 B"} left of ${fileSize(p.quota_bytes)}`;
}

// How full a person's mail is, 0 to 1, or null with no limit to be full against.
export function fullness(p: Pick<Person, "used_bytes" | "quota_bytes">): number | null {
  return p.quota_bytes ? Math.min(1, p.used_bytes / p.quota_bytes) : null;
}

// How a person's mail stands here: disabled in the mail server, open and syncing, or not open now.
export function mailState(p: Pick<Person, "disabled" | "opened" | "sync_healthy">): string {
  if (p.disabled) return "Disabled in Stalwart";
  if (!p.opened) return "Not open now";
  if (p.sync_healthy === false) return "Open, a sync is failing";
  return "Open";
}

// What a person spent on AI today against what they may: unknown while their mail isn't open.
export function spentToday(p: Pick<Person, "ai_spent_today_micros" | "ai_daily_limit_usd">): string {
  if (p.ai_spent_today_micros === null) return "Not known while their mail isn’t open";
  return `${dollars(p.ai_spent_today_micros / 1e6)} of ${dollars(p.ai_daily_limit_usd)}`;
}

// What the limit field starts as: empty where the person has the install's default.
export function limitShown(p: Pick<Person, "ai_daily_limit_usd">, fallback: number): string {
  return p.ai_daily_limit_usd === fallback ? "" : String(p.ai_daily_limit_usd);
}

export type Read<T> = { ok: true; value: T } | { ok: false; why: string };

export const LIMIT_WORDS = `A daily AI limit is a number of dollars above 0 and at most ${LIMITS.ai_daily_limit_usd}.`;
export const RETENTION_WORDS =
  `A removed person’s mail is kept at least ${LIMITS.retention_days_fewest} days and at most ${LIMITS.retention_days_most}.`;

// A daily AI limit as typed: dollars, a cent at the finest, or nothing for the install's default (null).
export function limitFrom(text: string): Read<number | null> {
  const typed = text.trim().replace(/^\$/, "");
  if (!typed) return { ok: true, value: null };
  const n = Number(typed);
  if (!Number.isFinite(n) || n <= 0 || n > LIMITS.ai_daily_limit_usd) return { ok: false, why: LIMIT_WORDS };
  const cents = Math.round(n * 100) / 100;
  return cents > 0 ? { ok: true, value: cents } : { ok: false, why: LIMIT_WORDS };
}

// The waiting period as typed: whole days, within the server's fewest and most.
export function retentionFrom(text: string): Read<number> {
  const typed = text.trim();
  const n = /^\d+$/.test(typed) ? Number(typed) : NaN;
  if (!Number.isInteger(n) || n < LIMITS.retention_days_fewest || n > LIMITS.retention_days_most) return { ok: false, why: RETENTION_WORDS };
  return { ok: true, value: n };
}
