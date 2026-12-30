// What a message's head and its trust line say, as the Mac's `MessageWords` says it.
import { isMine } from "../../lib/mine";
import { calling } from "../../lib/text";
import type { SenderFacts } from "../discovery";
import type { Body } from "./MessageHead";

// A header's list of people, a comma inside a quoted name kept in it.
const people = (header: string) => header.match(/(?:"[^"]*"|[^,"])+/g)?.map((p) => p.trim()).filter(Boolean) ?? [];
const addressOf = (person: string) => (/<([^<>]*)>/.exec(person)?.[1] ?? person).trim().toLowerCase();
const nameOf = (person: string) => (person.includes("<") ? person.slice(0, person.indexOf("<")) : "").replace(/^[\s"']+|[\s"']+$/g, "");

// "to you" when one of yours is among them, or no one is named; else the first one named; and how many more. A draft names whom it
// goes to, one of your own accounts among them, and no one while it names no one.
export function toWhom(to: string, mine: ReadonlySet<string>, draft = false): string {
  const all = people(to), first = all[0];
  if (draft && !first) return "";
  const more = all.length > 1 ? ` and ${all.length - 1} more` : "";
  if (!first || (!draft && all.some((p) => isMine(addressOf(p), mine)))) return `to you${more}`;
  return `to ${nameOf(first) || addressOf(first)}${more}`;
}

// Whom a reply goes on to: who wrote the message, or for one of your own the first it went to who isn't you, whom you follow up with. By
// their first name, an organisation whole, else the address.
interface Person { name?: string | null; addr: string | null }

export function replyLine(from: Person, sentTo: Person[], mine: ReadonlySet<string>): string {
  const yours = isMine((from.addr ?? "").toLowerCase(), mine);
  const to = yours ? sentTo.find((p) => p.addr && !isMine(p.addr.toLowerCase(), mine)) : from;
  const said = to && (calling(to.name, to.addr) ?? to.addr);
  return said ? `${yours ? "Follow up with" : "Reply to"} ${said}…` : "Reply…";
}

// A header's people, by name and address.
export const peopleIn = (header: string): Person[] => people(header).map((p) => ({ name: nameOf(p), addr: addressOf(p) }));

// When a message came, from its own header, by the clock and the calendar of whoever reads it; as the header wrote it where it is no
// date a browser reads.
export function saidWhen(header: string, now = new Date(), locale?: string): string {
  const at = new Date(header);
  if (Number.isNaN(at.getTime())) return header;
  const year = at.getFullYear() === now.getFullYear() ? {} : { year: "numeric" as const };
  return at.toLocaleString(locale, { weekday: "short", day: "numeric", month: "short", ...year, hour: "numeric", minute: "2-digit" });
}

// Where a mail is from: its sender's domain, and how much MailMind has had from them, or that they are new to it. One from your own
// domain is internal once your mail server confirms it (`own_domain`); until then its past counts for nothing, as anyone can write that name.
export interface Origin { domain: string; place: "Internal" | "External" | null; known: string | null }

export function originOf(address: string | null | undefined, facts: SenderFacts | null | undefined, own: Body["own_domain"] = null): Origin | null {
  const domain = (address ?? "").split("@").at(-1)!.toLowerCase();
  if (!address?.includes("@") || !domain) return null;
  if (own === "confirmed") return { domain, place: "Internal", known: null };
  if (own === "unconfirmed" || !facts || facts.count < 2) return { domain, place: "External", known: null };
  return { domain, place: null, known: `${facts.count} messages${facts.first_ago ? `, the first ${facts.first_ago} ago` : ""}` };
}
