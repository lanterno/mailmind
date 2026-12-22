// The core's contract as every shell reads it: mm-app's own types, which `just web gen` writes from the Rust (ts-rs) into
// the web shell's generated folder. A held list's rows are the contract's `MessageRow` (#90), so a field the core adds to
// a row reaches the page as it reaches the Mac, iPhone and Android apps. The routes' schema document says the same rows
// (`ViewRow`), and lib/core.test.ts holds the two to each other.
import type { Command } from "../../../shells/web/src/core/generated/Command";

export type { Addressee } from "../../../shells/web/src/core/generated/Addressee";
export type { Command } from "../../../shells/web/src/core/generated/Command";
export type { Conversation } from "../../../shells/web/src/core/generated/Conversation";
export type { Copy } from "../../../shells/web/src/core/generated/Copy";
export type { MessageRow } from "../../../shells/web/src/core/generated/MessageRow";
export type { Moved } from "../../../shells/web/src/core/generated/Moved";
export type { RowRange } from "../../../shells/web/src/core/generated/RowRange";
export type { ViewBatch } from "../../../shells/web/src/core/generated/ViewBatch";

// What the page asks of mail is the contract's `Command` too (#90): each goes to its route, `/api/command/<command>`, its
// body the command's other fields. lib/core.test.ts holds each command's body to the one its route's schema says.
export type CommandName = Command["command"];
export type CommandBody<N extends CommandName> = Command extends infer C ? (C extends { command: N } ? Omit<C, "command"> : never) : never;
