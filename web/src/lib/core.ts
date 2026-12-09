// The core's contract as every shell reads it: mm-app's own types, which `just web gen` writes from the Rust (ts-rs) into
// the web shell's generated folder. A held list's rows are the contract's `MessageRow` (#90), so a field the core adds to
// a row reaches the page as it reaches the Mac, iPhone and Android apps. The routes' schema document says the same rows
// (`ViewRow`), and lib/core.test.ts holds the two to each other.
export type { Addressee } from "../../../shells/web/src/core/generated/Addressee";
export type { MessageRow } from "../../../shells/web/src/core/generated/MessageRow";
export type { Moved } from "../../../shells/web/src/core/generated/Moved";
export type { RowRange } from "../../../shells/web/src/core/generated/RowRange";
export type { ViewBatch } from "../../../shells/web/src/core/generated/ViewBatch";
