// Step 0's one list: every account's Inbox of the fictional mailbox, a message a row.
import type { MailList } from "#contract/MailList";

export const DEMO_INBOX: MailList = { kind: "inboxes", grouped: false };

// The size of the mailbox the budgets are measured on; `?messages=N` asks for another on first load.
export const DEMO_MESSAGES = 100_000;
