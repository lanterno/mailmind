//! The contract: everything that crosses between the core and a shell.
//!
//! A shell shows lists of mail and changes mail, and asks both of the core in types declared here once. A list is a
//! view (`MailList`, `ListView`): the core holds its order and the shell only the rows near the screen. A change is a
//! `Command`. Every call is asked and answered; what the core tells a shell unasked is its events, which carry ids and
//! counts only. Nothing from inside the core crosses: a shell sees message keys, never row numbers.
//!
//! Who answers is the program that holds a person's mail: `mm-server`'s `App`, over HTTP for the page, and in their own
//! process, through UniFFI (`mm-ffi`), for the apps. A `Session` answers for a mailbox that is only a store, with no
//! mail server behind it, whose folders it lists and nothing more: as JSON lines (`wire`) for the browser's worker, the
//! desktop shell and the daemon, and through UniFFI for the apps' demos.

mod command;
mod list;
mod row;
mod session;
mod view;
pub mod wire;

pub use command::{Command, CommandDone, FilingVerb, MailFlag, SnoozePreset, SnoozeUntil, SnoozeWhen};
pub use list::{
    CloseView, FindRow, FolderSync, HearChange, LeftOut, MOST_SHOWN, MailLane, MailList, MailTab, OpenList, OpenedList,
    RowsShown, ShowRows, TabCounts, ViewAnswer,
};
pub use mm_kernel::{MailConversation, MessageCopy, MessageKey, Refusal, RowName};
pub use mm_store::DbKey;
pub use row::{Addressee, MessageRow};
pub use session::Session;
pub use view::{ListView, Moved, OpenedView, PAGE, RowRange, RowSource, ViewBatch};
