//! The contract's types as they cross (`mm_app`, which says what each field holds): each is `mm_app`'s own, its shape
//! written again here only for UniFFI to read, and held to it by the compiler.

use mm_app::{
    Addressee, Command, CommandDone, FilingVerb, FolderSync, LeftOut, MailConversation, MailFlag, MailLane, MailList,
    MailTab, MessageCopy, MessageKey, MessageRow, Moved, OpenedList, Refusal, RowName, RowRange, RowsShown,
    SnoozePreset, SnoozeUntil, SnoozeWhen, TabCounts, ViewAnswer, ViewBatch,
};

// A message's durable name: a number, in every language.
uniffi::custom_type!(MessageKey, i64, {
    remote,
    lower: |key| key.0,
    try_lift: |key| Ok(MessageKey(key)),
});

/// Why a session did not do what it was asked.
#[uniffi::remote(Error)]
#[uniffi(name = "CoreRefusal")]
pub enum Refusal {
    KeyDoesNotFit,
    NotFound { what: String },
    Invalid { detail: String },
    Storage { detail: String },
}

// ── how mail is named ──

/// A copy of a message: the message's key, the folder the copy is in and its uid there.
#[uniffi::remote(Record)]
pub struct MessageCopy {
    pub key: MessageKey,
    pub folder: String,
    pub uid: i64,
}

/// A conversation, by its account and its thread there.
#[uniffi::remote(Record)]
pub struct MailConversation {
    pub account: String,
    pub thread_id: String,
}

/// A row of a list: its copy, and the conversation it stands for where it stands for a whole one (`MessageRow.whole`).
#[uniffi::remote(Record)]
pub struct RowName {
    pub copy: MessageCopy,
    pub conversation: Option<MailConversation>,
}

// ── the lists ──

/// A list of mail a shell may show, which the core holds as a view.
#[uniffi::remote(Enum)]
pub enum MailList {
    /// One account's folder, as one row a conversation when `grouped`, held to a tab's rows where it is an Inbox's.
    Folder {
        account: String,
        folder: String,
        grouped: bool,
        only: Option<MailTab>,
    },
    /// Every account's Inbox as one.
    Inboxes {
        grouped: bool,
        only: Option<MailTab>,
    },
    /// What is hidden until it wakes, of the account named or of every one, as the three after it are.
    Snoozed {
        account: Option<String>,
    },
    Muted {
        account: Option<String>,
    },
    Waiting {
        account: Option<String>,
    },
    ReplyLater {
        account: Option<String>,
    },
    /// What a search finds, in the account named or in every one. A `lane`'s leaves out the Trash and Junk, and the
    /// Feed's what is archived.
    Search {
        q: String,
        account: Option<String>,
        thread: Option<String>,
        lane: Option<MailLane>,
    },
    /// The brief's: what needs you, what is safe to file, and a topic by its label.
    NeedsYou,
    SafeToFile,
    Topic {
        label: String,
    },
}

/// The rows of an Inbox a tab shows.
#[uniffi::remote(Enum)]
pub enum MailTab {
    Everything,
    NeedsYou,
    Unread,
}

/// A search shown as a list of its own kind: the newsletters still to be read, or the receipts.
#[uniffi::remote(Enum)]
pub enum MailLane {
    Feed,
    Papertrail,
}

/// How many rows each of an Inbox's tabs holds.
#[uniffi::remote(Record)]
pub struct TabCounts {
    pub everything: u32,
    pub needs_you: u32,
    pub unread: u32,
}

/// The rows a shell shows of a list: `count` of them, from `first`.
#[uniffi::remote(Record)]
pub struct RowsShown {
    pub first: u32,
    pub count: u32,
}

/// How far the reading of a list's folder from its server had come as the list opened.
#[uniffi::remote(Enum)]
pub enum FolderSync {
    Done,
    Syncing,
    Failed,
    CatchingUp,
}

/// A view opened: the number it is asked by from then on, and its first window.
#[uniffi::remote(Record)]
pub struct OpenedList {
    pub view: u32,
    pub batch: ViewBatch,
    pub sync: FolderSync,
    pub counts: Option<TabCounts>,
    pub leaves_out: LeftOut,
}

/// Whether a list holds none of what is snoozed, and of what is muted.
#[uniffi::remote(Record)]
pub struct LeftOut {
    pub snoozed: bool,
    pub muted: bool,
}

/// What a view sends as another window is shown, or as it hears its list change: none where the shell lacks nothing.
#[uniffi::remote(Record)]
pub struct ViewAnswer {
    pub batch: Option<ViewBatch>,
    pub counts: Option<TabCounts>,
}

/// The rows a shell lacks, and which to keep.
#[uniffi::remote(Record)]
pub struct ViewBatch {
    pub total: u32,
    pub held_first: u32,
    pub held_count: u32,
    pub ranges: Vec<RowRange>,
    pub moved: Option<Vec<Moved>>,
}

/// Rows that start at one position in the list.
#[uniffi::remote(Record)]
pub struct RowRange {
    pub first: u32,
    pub rows: Vec<MessageRow>,
}

/// Rows a shell holds that a changed list still holds as they were: `count` of them, from place `from` to place `to`.
#[uniffi::remote(Record)]
pub struct Moved {
    pub from: u32,
    pub to: u32,
    pub count: u32,
}

/// One row as a list shows it.
#[uniffi::remote(Record)]
pub struct MessageRow {
    pub key: MessageKey,
    pub account: String,
    pub folder: String,
    pub uid: i64,
    pub sender: String,
    pub sender_address: String,
    pub sent_to: Vec<Addressee>,
    pub sent_to_more: u32,
    pub subject: String,
    pub snippet: String,
    /// Seconds since 1970 UTC; 0 when the message has no date.
    pub date: i64,
    /// How long ago it came, as the list says it; empty in a session's own list, whose shell formats `date`.
    pub when: String,
    pub unread: bool,
    pub flagged: bool,
    pub attachment: bool,
    pub junk: bool,
    pub thread: String,
    pub count: u32,
    pub thread_count: u32,
    /// Whether the row stands for its whole conversation, which a command then names with it.
    pub whole: bool,
    pub needs_you: bool,
    pub reply_worthy: bool,
    pub action: String,
    pub summary: String,
    pub bucket: Option<String>,
}

/// One person a message went to: the name it was written with, if any, and their address.
#[uniffi::remote(Record)]
pub struct Addressee {
    pub name: Option<String>,
    pub address: String,
}

// ── the commands ──

/// A change a shell asks of a person's mail.
#[uniffi::remote(Enum)]
pub enum Command {
    File {
        verb: FilingVerb,
        rows: Vec<RowName>,
    },
    Move {
        to: String,
        rows: Vec<RowName>,
    },
    Flag {
        flag: MailFlag,
        on: bool,
        rows: Vec<RowName>,
    },
    /// The rows' own messages were opened, so they are read: the shell says so by itself, and nobody asked.
    Opened {
        rows: Vec<RowName>,
    },
    Snooze {
        rows: Vec<RowName>,
        when: SnoozeWhen,
    },
    Unsnooze {
        rows: Vec<RowName>,
    },
    Mute {
        rows: Vec<RowName>,
    },
    Unmute {
        rows: Vec<RowName>,
    },
    ReplyLater {
        on: bool,
        rows: Vec<RowName>,
    },
    DismissFollowUp {
        rows: Vec<RowName>,
    },
    /// Take back what a command did, by the group its answer named, or with none the last thing done that can be.
    Undo {
        group: Option<String>,
    },
    RetryChange {
        id: i64,
    },
    DiscardChange {
        id: i64,
    },
}

#[uniffi::remote(Enum)]
pub enum FilingVerb {
    Archive,
    Trash,
    Junk,
}

#[uniffi::remote(Enum)]
pub enum MailFlag {
    Flagged,
    Seen,
}

/// When snoozed mail wakes, in the person's own zone.
#[uniffi::remote(Enum)]
pub enum SnoozePreset {
    LaterToday,
    Tomorrow,
    Weekend,
    NextWeek,
}

/// A time snoozed mail wakes at: seconds since 1970 UTC, or a time as text (ISO 8601, read in the person's zone).
#[uniffi::remote(Enum)]
pub enum SnoozeUntil {
    Seconds(i64),
    Text(String),
}

#[uniffi::remote(Enum)]
pub enum SnoozeWhen {
    Preset(SnoozePreset),
    Until(SnoozeUntil),
}

/// What a command came to.
#[uniffi::remote(Record)]
pub struct CommandDone {
    pub count: u32,
    pub failed: u32,
    pub rows_failed: u32,
    pub partial: bool,
    pub filed: Vec<MessageCopy>,
    pub undo_group: Option<String>,
    pub until: Option<i64>,
    pub undone: Option<String>,
    pub waiting_for_full_run: u32,
}
