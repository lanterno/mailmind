// Read only (MAILMIND_PROFILE, or the Mac app's Settings › General) changes nothing on a mail server. The server refuses each
// change that would reach one up front, with a 409 that says `read_only`, so nothing waits for a later run; what changes only
// this Mac (reading, a rule, AI, a draft kept here) still works. The page says what the Mac app says, less where to turn it
// off: here read only comes from how MailMind was started, and the page's Settings has no switch for it.
import type { ApiError } from "./api/client";

// The status menu's note while read only is on.
export const READ_ONLY_NOTE = "Read only is on: MailMind changes nothing on your mail servers, so sending, filing and starring are "
  + "turned off.";

// What a change refused read-only says, wherever it was asked for.
export const READ_ONLY_REFUSED = "Read only is on, so nothing was changed.";

// What an Undo says of a group that only partly went back, where read only kept `waiting` of the `failed` members on the
// stack: they would have asked a server, so pressing z again here only meets the same refusal.
export const undoWaits = (failed: number, waiting: number) => (waiting >= failed
  ? `${failed} couldn’t be restored while read only is on — undo again once it’s off`
  : `${failed} couldn’t be restored — ${waiting} of them wait until read only is off`);

// Whether `e` is the server's refusal of a change because it runs read-only: an ApiError whose problem said `read_only`.
export const refusedReadOnly = (e: unknown) => (e as Partial<Pick<ApiError, "readOnly">> | null)?.readOnly === true;

// What a failure says: the read-only words for a read-only refusal, ahead of any other reading of a 409, else `otherwise`.
export const readOnlyOr = (e: unknown, otherwise: string) => (refusedReadOnly(e) ? READ_ONLY_REFUSED : otherwise);
