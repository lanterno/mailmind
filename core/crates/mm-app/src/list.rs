//! Which list of mail a view is of, and what a shell asks of one: to open it with the rows it shows first (`OpenList`),
//! to show others as it scrolls (`ShowRows`), to hear that the list may have changed (`HearChange`), and to let it go
//! (`CloseView`). One row alone, of mail a shell didn't come to from a list, is asked for by `FindRow`. The windowing
//! itself is `view`'s.
//!
//! Every call is asked and answered, and what a view sends comes in the answer: nothing is pushed to a shell but
//! events, which say that mail changed and never what it is.

use mm_discovery::query::QuerySpec;
use mm_kernel::{MessageKey, RowName};
use serde::{Deserialize, Serialize};

use crate::view::ViewBatch;

/// A list of mail a shell may show, which the core holds as a view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum MailList {
    /// One account's folder, newest first, as one row a conversation when `grouped`, held to the rows a tab shows where
    /// it is an Inbox's.
    Folder {
        account: String,
        folder: String,
        #[serde(default)]
        grouped: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        only: Option<MailTab>,
    },
    /// Every account's Inbox as one.
    Inboxes {
        #[serde(default)]
        grouped: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        only: Option<MailTab>,
    },
    /// What is hidden until it wakes, of the account named or of every one, as the three after it are.
    Snoozed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        account: Option<String>,
    },
    /// The conversations silenced.
    Muted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        account: Option<String>,
    },
    /// The conversations waiting on someone's reply.
    Waiting {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        account: Option<String>,
    },
    /// The conversations put aside to reply to later.
    ReplyLater {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        account: Option<String>,
    },
    /// What a search finds, in the account named, or with none named in every one; or in one conversation of the
    /// account. A `lane`'s leaves out the Trash and Junk, as a folder's list does, and the Feed's what is archived.
    Search {
        q: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        account: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        thread: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        lane: Option<MailLane>,
    },
    /// The brief's: what needs you, what is safe to file, and a topic by the label the brief gave it. The first two
    /// have their braces so that a field they don't have is refused too.
    NeedsYou {},
    SafeToFile {},
    Topic {
        label: String,
    },
}

impl MailList {
    /// The account it names, if it names one.
    pub fn account(&self) -> Option<&str> {
        match self {
            MailList::Folder { account, .. } => Some(account),
            MailList::Snoozed { account }
            | MailList::Muted { account }
            | MailList::Waiting { account }
            | MailList::ReplyLater { account }
            | MailList::Search { account, .. } => account.as_deref(),
            MailList::Inboxes { .. } | MailList::NeedsYou {} | MailList::SafeToFile {} | MailList::Topic { .. } => None,
        }
    }

    /// What it leaves out of what a person puts aside. A folder, the Inboxes and the brief's lists hold none of it. A
    /// search finds what is muted, and what is snoozed only where it asks for that. Snoozed and Muted hold their own
    /// whatever else is done with it; Waiting and Reply later hold what is snoozed, and leave a conversation out for as
    /// long as it is muted.
    pub fn leaves_out(&self) -> LeftOut {
        match self {
            MailList::Folder { .. }
            | MailList::Inboxes { .. }
            | MailList::NeedsYou {}
            | MailList::SafeToFile {}
            | MailList::Topic { .. } => LeftOut { snoozed: true, muted: true },
            MailList::Search { q, .. } => {
                LeftOut { snoozed: !QuerySpec::parse(q, |_| None).finds_snoozed(), muted: false }
            }
            MailList::Snoozed { .. } | MailList::Muted { .. } => LeftOut { snoozed: false, muted: false },
            MailList::Waiting { .. } | MailList::ReplyLater { .. } => LeftOut { snoozed: false, muted: true },
        }
    }
}

/// The rows of an Inbox a tab shows: every one, those that need you, or those unread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum MailTab {
    Everything,
    NeedsYou,
    Unread,
}

/// A search shown as a list of its own kind: the newsletters still to be read, or the receipts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum MailLane {
    Feed,
    Papertrail,
}

/// How many rows each of an Inbox's tabs holds, the copy kept for the reader left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct TabCounts {
    pub everything: u32,
    pub needs_you: u32,
    pub unread: u32,
}

/// The most rows a shell may show of a list at once, a tall screen's many times over: more is refused.
pub const MOST_SHOWN: u32 = 500;

/// The rows a shell shows of a list: `count` of them, from `first`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RowsShown {
    pub first: u32,
    pub count: u32,
}

impl RowsShown {
    /// Whether it asks for more rows than a shell may show at once (`MOST_SHOWN`).
    pub fn too_many(self) -> bool {
        self.count > MOST_SHOWN
    }
}

/// Open a list as a view (`OpenedList`), with the rows a shell shows first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct OpenList {
    pub list: MailList,
    /// The row open in the reader, which an Inbox's tab, and a search as it hears a change, holds where it stands
    /// though it no longer fits: read, a message opened from Unread stays until the reader moves on. Open as a
    /// conversation, it names that one too, whose row is held whichever of its messages the row shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub keep: Option<RowName>,
    pub shown: RowsShown,
}

/// Show other rows of a view, as its shell scrolls (`ViewAnswer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ShowRows {
    pub view: u32,
    pub shown: RowsShown,
}

/// Have a view hear that its list may have changed, with the row open in the reader now, as in `OpenList`
/// (`ViewAnswer`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HearChange {
    pub view: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub keep: Option<RowName>,
}

/// Let a view go, which its shell no longer shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct CloseView {
    pub view: u32,
}

/// The row an account's folder lists of one message, by its uid there, or by its key where that isn't known: what a
/// shell shows of mail it didn't come to from a list, such as a notification's or what an Undo brought back
/// (`MessageRow`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct FindRow {
    pub account: String,
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub uid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub key: Option<MessageKey>,
}

/// A view opened: the number it is asked by from then on, and its first window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct OpenedList {
    pub view: u32,
    pub batch: ViewBatch,
    pub sync: FolderSync,
    /// How many rows each tab holds, where the list is one of an Inbox's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub counts: Option<TabCounts>,
    pub leaves_out: LeftOut,
}

/// Whether a list holds none of what is snoozed, and of what is muted: a row put aside so is off it at once, where a
/// list that goes on holding it keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct LeftOut {
    pub snoozed: bool,
    pub muted: bool,
}

/// How far the reading of a list's folder from its server had come as the list opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum FolderSync {
    /// It is read, or the list has no folder to read.
    #[default]
    Done,
    /// Its first read has begun and isn't over.
    Syncing,
    Failed,
    /// Its newest mail is here, and the rest is still coming.
    CatchingUp,
}

/// What a view sends as another window is shown, or as it hears its list change: none where the shell lacks nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ViewAnswer {
    pub batch: Option<ViewBatch>,
    /// How many rows each tab holds now, where the list is one of an Inbox's and it heard a change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub counts: Option<TabCounts>,
}
