// The core's contract, as every client reads it (#90): the lists it holds as views, and the commands that change mail. The
// types are mm-app's own, which `just gen-api` writes from the Rust (ts-rs) into contract.gen/, so a field the core adds to
// a row reaches the page as it reaches the Mac, iPhone and Android apps.
import type { CloseView } from "./contract.gen/CloseView";
import type { Command } from "./contract.gen/Command";
import type { CommandDone } from "./contract.gen/CommandDone";
import type { FindRow } from "./contract.gen/FindRow";
import type { HearChange } from "./contract.gen/HearChange";
import type { MessageRow } from "./contract.gen/MessageRow";
import type { OpenedList } from "./contract.gen/OpenedList";
import type { OpenList } from "./contract.gen/OpenList";
import type { ShowRows } from "./contract.gen/ShowRows";
import type { ViewAnswer } from "./contract.gen/ViewAnswer";

export type { Command } from "./contract.gen/Command";
export type { CommandDone } from "./contract.gen/CommandDone";
export type { FilingVerb } from "./contract.gen/FilingVerb";
export type { LeftOut } from "./contract.gen/LeftOut";
export type { MailFlag } from "./contract.gen/MailFlag";
export type { MailList } from "./contract.gen/MailList";
export type { MailTab } from "./contract.gen/MailTab";
export type { MessageCopy } from "./contract.gen/MessageCopy";
export type { MessageRow } from "./contract.gen/MessageRow";
export type { Moved } from "./contract.gen/Moved";
export type { OpenedList } from "./contract.gen/OpenedList";
export type { RowName } from "./contract.gen/RowName";
export type { RowRange } from "./contract.gen/RowRange";
export type { RowsShown } from "./contract.gen/RowsShown";
export type { SnoozePreset } from "./contract.gen/SnoozePreset";
export type { SnoozeWhen } from "./contract.gen/SnoozeWhen";
export type { TabCounts } from "./contract.gen/TabCounts";
export type { ViewAnswer } from "./contract.gen/ViewAnswer";
export type { ViewBatch } from "./contract.gen/ViewBatch";

// Each call of the contract's, by the path it is posted to: what it asks, and what it is answered. The routes' schema
// document only names these types, so `post` reads them from here (api/types.ts), and contract.test.ts holds the paths here
// to the document's.
export interface Calls {
  "/api/view/open": { asks: OpenList; answers: OpenedList };
  "/api/view/show": { asks: ShowRows; answers: ViewAnswer };
  "/api/view/hear": { asks: HearChange; answers: ViewAnswer };
  "/api/view/close": { asks: CloseView; answers: null };
  "/api/view/row": { asks: FindRow; answers: MessageRow };
  "/api/command": { asks: Command; answers: CommandDone };
}
