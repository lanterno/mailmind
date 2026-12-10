// What a list shows, the same shape from a folder and from a search. Each list row says what the AI's verdict asks of
// you (`needsYou`); the page reads that and never works it out.
import type { AnyOf, GetAnswers } from "../../lib/api/types";
import { copyId } from "../../lib/copy";
import type { MessageRow } from "../../lib/core";
import { isMine } from "../../lib/mine";
import { calling } from "../../lib/text";

// A row of any of a folder's lists: a folder's own, Snoozed, Muted, Waiting or Reply later.
export type FolderRow = AnyOf<GetAnswers["/api/messages"]["items"][number]>;
export type SearchRow = Extract<GetAnswers["/api/search"], { items: unknown }>["items"][number];
export type FolderInfo = GetAnswers["/api/folders"]["folders"][number];
// One of the people a message went to, as its To or Cc names them.
export type Addressee = FolderRow["sent_to"][number];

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
  action: string;
  summary: string;
  needsYou: boolean;
  at?: number;          // its place in its list, where the list is held as the core's view (listView.ts)
}

export function fromFolder(it: FolderRow): Row {
  return {
    id: copyId(it),
    key: it.key,
    uid: it.uid,
    account: it.account,
    folder: it.folder,
    fromName: it.from_name,
    fromAddr: it.from_addr,
    sentTo: it.sent_to,
    sentToMore: it.sent_to_more,
    subject: it.subject,
    snippet: it.snippet,
    when: it.waiting_label || it.when,
    ts: it.ts ?? null,
    date: "",
    seen: Boolean(it.seen),
    flagged: Boolean(it.flagged),
    hasAttach: Boolean(it.has_attach),
    isJunk: Boolean(it.is_junk),
    replyWorthy: Boolean(it.reply_worthy),
    bucket: it.bucket,
    threadId: it.thread_id ?? "",
    count: it.count ?? 1,
    threadCount: it.thread_count ?? it.count ?? 1,
    action: String(it.action ?? "").trim(),
    summary: it.summary ?? "",
    needsYou: Boolean(it.needs_you),
  };
}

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
    action: it.action,
    summary: it.summary,
    needsYou: it.needs_you,
    at,
  };
}

export function fromSearch(it: SearchRow): Row {
  return {
    id: copyId(it),
    key: it.key,
    uid: it.uid,
    account: it.account,
    folder: it.folder,
    fromName: it.from_name,
    fromAddr: it.from_addr,
    sentTo: it.sent_to,
    sentToMore: it.sent_to_more,
    subject: it.subject,
    snippet: it.snippet,
    when: it.when,
    ts: null,
    date: it.date ?? "",
    seen: Boolean(it.seen),
    flagged: Boolean(it.flagged),
    hasAttach: Boolean(it.has_attach),
    isJunk: Boolean(it.is_junk),
    replyWorthy: Boolean(it.reply_worthy),
    bucket: it.bucket,
    threadId: it.thread_id ?? "",
    count: 1,
    threadCount: 1,
    action: String(it.action ?? "").trim(),
    summary: (it as { summary?: string }).summary ?? "",
    needsYou: Boolean(it.needs_you),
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

// A row that stands for a whole conversation: it opens in the conversation view, and files whole.
export const isConversation = (r: Row, grouped: boolean, folder = r.folder) =>
  grouped && r.count > 1 && Boolean(r.threadId) && !/draft/i.test(folder);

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

// How filing went, in words. What was queued goes once the server answers again: read only queues nothing, it refuses.
export function filedWords(verb: string, r: { count?: number; failed?: number; status?: string | null; queued?: unknown }, to?: string): string {
  const n = r.count || 1;
  const later = r.status === "queued" || r.queued ? " · once the server is back" : "";
  const where = to ? ` to ${to}` : "";
  return (r.failed ? `${verb} ${n} of ${n + r.failed}${where} — the rest stayed` : n > 1 ? `${verb} ${n} messages${where}` : `${verb}${where}`) + later;
}

// A label as the search grammar takes it. A name can hold a space or a quote, and shlex reads it back through either.
export const labelQuery = (name: string) => `label:"${name.replace(/(["\\])/g, "\\$1")}"`;
