//! The commands: what a shell asks to change of a person's mail. A list shows mail; a command files it, marks it, hides
//! it for a while, says what a conversation is to a person (muted, to reply to later, no longer waited on), takes back
//! what was filed, moved, snoozed or muted, or asks again for a change that was given up on.
//!
//! A command names mail one way, by the rows it is about (`RowName`): each a copy as a shell holds it, by its message
//! key, its folder and its uid there, and the conversation the row stands for where it stands for one
//! (`MessageRow::whole`). One row or five thousand are one command, one Undo takes it back, and its answer says how it
//! went (`CommandDone`).
//!
//! What runs one is the program that reaches the mail (`mm-server`'s `commands`): each through its context's use case,
//! so through the Mailbox's one path for a change to mail on a server.

use mm_kernel::{MessageCopy, RowName};
use serde::{Deserialize, Serialize};

/// Where a filing verb sends mail: its account's Archive, its Trash, or its Junk, which says the sender is unwanted
/// and so takes one message, never a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum FilingVerb {
    Archive,
    Trash,
    Junk,
}

impl FilingVerb {
    pub const ALL: [FilingVerb; 3] = [FilingVerb::Archive, FilingVerb::Trash, FilingVerb::Junk];

    /// The verb's word, as the command names it.
    pub fn word(self) -> &'static str {
        match self {
            FilingVerb::Archive => "archive",
            FilingVerb::Trash => "trash",
            FilingVerb::Junk => "junk",
        }
    }
}

/// The marks a command sets or takes off a copy: read, and starred. The rest a server keeps (answered, a draft,
/// deleted) are the app's to set, never a command's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum MailFlag {
    Flagged,
    Seen,
}

impl MailFlag {
    pub fn word(self) -> &'static str {
        match self {
            MailFlag::Flagged => "flagged",
            MailFlag::Seen => "seen",
        }
    }
}

/// When snoozed mail wakes, in the person's own zone: later today, tomorrow morning, the weekend or next week.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SnoozePreset {
    LaterToday,
    Tomorrow,
    Weekend,
    NextWeek,
}

impl SnoozePreset {
    pub const ALL: [SnoozePreset; 4] =
        [SnoozePreset::LaterToday, SnoozePreset::Tomorrow, SnoozePreset::Weekend, SnoozePreset::NextWeek];

    pub fn word(self) -> &'static str {
        match self {
            SnoozePreset::LaterToday => "later_today",
            SnoozePreset::Tomorrow => "tomorrow",
            SnoozePreset::Weekend => "weekend",
            SnoozePreset::NextWeek => "next_week",
        }
    }
}

/// A time snoozed mail wakes at: seconds since 1970 UTC, or a time as text (ISO 8601, read in the person's zone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SnoozeUntil {
    Seconds(#[cfg_attr(feature = "ts", ts(type = "number"))] i64),
    Text(String),
}

/// When a snooze wakes: a preset, or a time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SnoozeWhen {
    Preset(SnoozePreset),
    Until(SnoozeUntil),
}

/// A change a shell asks of a person's mail. The core answers one that files, moves, marks or asks again once it is
/// accepted: the lists show it from then on, and what becomes of it on the mail's server reaches the shell as its lists
/// change, or as an event where the server won't have it. An `undo` answers once it was carried out, saying what went
/// back and what didn't, and a `discard_change` once the change is withdrawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Command {
    /// File the rows by a verb: a conversation's row takes what the conversation has in the row's folder, but for
    /// `junk`, which is said of one sender's message.
    File { verb: FilingVerb, rows: Vec<RowName> },
    /// Move the rows, all of one account, to a folder of that account's a person picked, as `file` files them.
    Move { to: String, rows: Vec<RowName> },
    /// Set a mark on the rows, or take it off, so that each reads as asked: a conversation's row reads as read when
    /// none of it is unread, and as starred when any of it is, so marking one read, or taking its star off, takes each
    /// message of it in the row's folder that stands in the way, and the other way round the row's own message alone.
    Flag { flag: MailFlag, on: bool, rows: Vec<RowName> },
    /// The rows' own messages were opened, so they are read. A shell says so by itself, and marks them as `flag` would,
    /// but nobody asked: one its server won't have marked is as it was, with nothing said and nothing in the tray.
    Opened { rows: Vec<RowName> },
    /// Hide the rows until they wake: a conversation's row takes all of it, in every folder.
    Snooze { rows: Vec<RowName>, when: SnoozeWhen },
    /// Wake snoozed rows now.
    Unsnooze { rows: Vec<RowName> },
    /// Silence the conversations the rows are in: their mail is read as it comes, and they leave the Inbox.
    Mute { rows: Vec<RowName> },
    /// Let muted conversations speak again.
    Unmute { rows: Vec<RowName> },
    /// Put the rows' conversations in the stack to reply to later (`on`), or take them off it: done with.
    ReplyLater { on: bool, rows: Vec<RowName> },
    /// Wait on the rows' conversations no more, or be reminded of them: nothing starts another reminder of one.
    DismissFollowUp { rows: Vec<RowName> },
    /// Take back what a command did, by the group its answer named (`CommandDone::undo_group`), or with none named the
    /// last thing done that can be. Filing, moving, a snooze and a mute can; a mark, waking, unmuting, putting aside
    /// and waiting no more can't, and an `undo` after one of those takes back what was done before it.
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        group: Option<String>,
    },
    /// Ask again for a change that was given up on (`error` in the tray), by the id the tray names it by. One still
    /// waiting is asked again on its own, and is not found here.
    RetryChange {
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Drop a change its server hasn't taken: its mail stays as the server has it.
    DiscardChange {
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
}

impl Command {
    /// The command's word, as its JSON names it.
    pub fn word(&self) -> &'static str {
        match self {
            Command::File { .. } => "file",
            Command::Move { .. } => "move",
            Command::Flag { .. } => "flag",
            Command::Opened { .. } => "opened",
            Command::Snooze { .. } => "snooze",
            Command::Unsnooze { .. } => "unsnooze",
            Command::Mute { .. } => "mute",
            Command::Unmute { .. } => "unmute",
            Command::ReplyLater { .. } => "reply_later",
            Command::DismissFollowUp { .. } => "dismiss_follow_up",
            Command::Undo { .. } => "undo",
            Command::RetryChange { .. } => "retry_change",
            Command::DiscardChange { .. } => "discard_change",
        }
    }

    /// The rows it is about, none for one that names no mail.
    pub fn rows(&self) -> Option<&[RowName]> {
        match self {
            Command::File { rows, .. }
            | Command::Move { rows, .. }
            | Command::Flag { rows, .. }
            | Command::Opened { rows }
            | Command::Snooze { rows, .. }
            | Command::Unsnooze { rows }
            | Command::Mute { rows }
            | Command::Unmute { rows }
            | Command::ReplyLater { rows, .. }
            | Command::DismissFollowUp { rows } => Some(rows),
            Command::Undo { .. } | Command::RetryChange { .. } | Command::DiscardChange { .. } => None,
        }
    }
}

/// What a command came to: what a shell says of it, and what it may offer next. What a command has nothing to say of is
/// zero, false or none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct CommandDone {
    /// How many it took: the messages filed, moved, marked, hidden or woken, or the conversations muted, put aside or
    /// waited on no more. Of an `undo`, how many of the things it takes back went back: each message filed or moved,
    /// each conversation muted, and a snooze as one, however many it hid.
    pub count: u32,
    /// How many it didn't, which are as they were: messages of its rows, or of the things an `undo` was to take back.
    pub failed: u32,
    /// Of the rows it was about, how many had nothing taken, as nothing they name is there any more; and whether any
    /// had only some of its messages taken.
    pub rows_failed: u32,
    pub partial: bool,
    /// The copies it filed or moved, as they were: they have left the lists.
    pub filed: Vec<MessageCopy>,
    /// The group an `undo` names to take it back; none where nothing can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub undo_group: Option<String>,
    /// When what it hid wakes, in seconds since 1970 UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub until: Option<i64>,
    /// What an `undo` took back, in the words it was done in (`Archived`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub undone: Option<String>,
    /// Of `failed`, how many an `undo` kept to take back in a run that isn't read only, as they ask a server.
    pub waiting_for_full_run: u32,
}
