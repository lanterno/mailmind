// What a list shows, the same shape from every list. Each list row says what the AI's verdict asks of
// you (`needsYou`); the page reads that and never works it out.
import type { GetAnswers } from "../../lib/api/types";
import { copyId } from "../../lib/copy";
import type { CommandDone, MessageRow } from "../../lib/contract";
import { isMine } from "../../lib/mine";
import { calling } from "../../lib/text";

export type FolderInfo = GetAnswers["/api/folders"]["folders"][number];
// One of the people a message went to, as its To or Cc names them, as the digest's rows name them.
export type Addressee = GetAnswers["/api/digest"]["items"][number]["sent_to"][number];

// A row is a copy: its key, folder and uid name it to the server, and `id` (`copyId`) on the page.
export interface Row {
  id: string;
  key: number;
  uid: number;
  account: string;
  folder: string;
  fromName: string | null;
  fromAddr: string | null;
  sentTo: Addressee[];  // the first two its To, then its Cc, name, which a row of your own names
  sentToMore: number;   // and how many more
  subject: string;
  snippet: string;
  when: string;
  ts: number | null;
  date: string;         // the day it came, YYYY-MM-DD, which Paper Trail sorts into months; empty for none
  seen: boolean;
  flagged: boolean;
  hasAttach: boolean;
  isJunk: boolean;
  replyWorthy: boolean;
  bucket: string | null;
  threadId: string;
  count: number;       // how many of its conversation this list holds, which is what filing the row takes
  threadCount: number; // all of it, in every folder, which is what opening it shows
  whole: boolean;      // it stands for its whole conversation, as the core says (`MessageRow.whole`)
  action: string;
  summary: string;
  needsYou: boolean;
  at?: number;          // its place in its list, where the list is held as the core's view (listView.ts)
}

// Whether the row `now` is the one that was `was`: the same message's, or the same conversation's. A conversation's row is its
// latest message in the list, so mail that comes in it makes the row another message's, as filing that one does, and mail that
// comes after a message alone makes a conversation of it. In a list of messages no row is whole, and each stays its own.
export const sameRow = (was: Row, now: Row) =>
  was.id === now.id || ((was.whole || now.whole) && was.account === now.account && was.threadId === now.threadId);

// The day a moment in seconds falls on here, as YYYY-MM-DD.
function dayOf(seconds: number): string {
  const d = new Date(seconds * 1000), two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

// A held list's row (listView.ts), the contract's own (`MessageRow`), at its place `at` in its list. A row says nothing
// for a message with no subject, no date or no sender's name, and the page says "(no subject)" as it does everywhere.
export function fromView(it: MessageRow, at: number): Row {
  return {
    id: copyId(it),
    key: it.key,
    uid: it.uid,
    account: it.account,
    folder: it.folder,
    fromName: it.sender || null,
    fromAddr: it.sender_address || null,
    sentTo: it.sent_to.map((p) => ({ name: p.name, addr: p.address })),
    sentToMore: it.sent_to_more,
    subject: it.subject || "(no subject)",
    snippet: it.snippet,
    when: it.when,
    ts: it.date || null,
    date: it.date ? dayOf(it.date) : "",
    seen: !it.unread,
    flagged: it.flagged,
    hasAttach: it.attachment,
    isJunk: it.junk,
    replyWorthy: it.reply_worthy,
    bucket: it.bucket,
    threadId: it.thread,
    count: it.count,
    threadCount: it.thread_count,
    whole: it.whole,
    action: it.action,
    summary: it.summary,
    needsYou: it.needs_you,
    at,
  };
}

// Whom a row names, and the avatar beside it: for mail from one of your own addresses, the people it went to ("To Ada",
// "To Ada, Lin +2"), each by first name or an organisation whole (`calling`), else by address, and the first of them in the
// avatar; else who sent it. Your own that went to no one else is named by who wrote it, as the reader names it.
export interface Who { name: string; avatarName: string | null; avatarAddr: string | null }

export function whoOf(r: Pick<Row, "fromName" | "fromAddr" | "sentTo" | "sentToMore">, mine: ReadonlySet<string>): Who {
  const sender = { name: r.fromName || r.fromAddr || "", avatarName: r.fromName, avatarAddr: r.fromAddr };
  if (!r.fromAddr || !isMine(r.fromAddr.toLowerCase(), mine)) return sender;
  const others = r.sentTo.filter((p) => !isMine(p.addr.toLowerCase(), mine));
  const first = others[0];
  if (!first) return sender;
  const names = others.map((p) => calling(p.name, p.addr) ?? p.addr).join(", ");
  return { name: `To ${names}${r.sentToMore ? ` +${r.sentToMore}` : ""}`, avatarName: first.name, avatarAddr: first.addr };
}

export type InboxTab = "needs" | "all" | "unread";

// The Inbox's tabs. A message you just opened stays put until you move on.
export function inTab(rows: Row[], tab: InboxTab, openId: string | null): Row[] {
  if (tab === "needs") return rows.filter((r) => r.needsYou || r.id === openId);
  if (tab === "unread") return rows.filter((r) => !r.seen || r.id === openId);
  return rows;
}

// Day sections go only on real folders listed newest first; a virtual folder sorts by a clock of its own.
export const inDaySections = (rows: Row[], folder: string) =>
  !folder.startsWith("__") && rows.every((r, i) => r.ts !== null && (i === 0 || (rows[i - 1]!.ts ?? 0) >= r.ts));

export const VIRTUAL_TITLE: Record<string, string> = {
  __snoozed__: "Snoozed", __muted__: "Muted", __waiting__: "Waiting", __replylater__: "Reply later", __screener__: "Screener",
};
export const FOLDER_ICON: Record<string, string> = {
  inbox: "inbox", sent: "send", drafts: "file", archive: "archive", all: "archive", trash: "trash", junk: "ban", custom: "folder",
};

export function roleLabel(f: FolderInfo): string {
  if (f.role === "custom") return f.name;
  if (f.role === "all") return "All mail";
  return f.role.charAt(0).toUpperCase() + f.role.slice(1);
}

export function folderTitle(name: string, folders: FolderInfo[] | undefined): string {
  if (VIRTUAL_TITLE[name]) return VIRTUAL_TITLE[name]!;
  const known = folders?.find((f) => f.name === name);
  return known ? roleLabel(known) : name;
}

// How filing one row went, in words.
export function filedWords(verb: string, { count, failed }: Pick<CommandDone, "count" | "failed">, to?: string): string {
  const where = to ? ` to ${to}` : "";
  return failed ? `${verb} ${count} of ${count + failed}${where} — the rest stayed` : count > 1 ? `${verb} ${count} messages${where}` : `${verb}${where}`;
}

// A label as the search grammar takes it. A name can hold a space or a quote, and shlex reads it back through either.
export const labelQuery = (name: string) => `label:"${name.replace(/(["\\])/g, "\\$1")}"`;
