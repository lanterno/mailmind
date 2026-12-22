//! The commands: what a shell asks to change of a person's mail. A view shows mail; a command files it, marks it, hides
//! it for a while, says what a conversation is to a person (muted, to reply to later, no longer waited on), takes back
//! what was filed, moved, snoozed or muted, or asks again for a change that was given up on.
//!
//! A command names mail as a shell holds it: a copy by its message key, its folder and its uid there, never a row
//! number, and a conversation by its account and thread. What runs one is the program that reaches the mail: the
//! server runs each through the Mailbox's one path for a change to mail on a server (`mm_mailbox::commands`, through
//! its filing and its undo), and what a conversation is to a person through Attention's, and answers what its use case
//! says. A session over a store alone reaches no server, so the wire carries no command yet.

use mm_kernel::MessageKey;
use serde::{Deserialize, Serialize};

/// A copy of a message as a shell names it: the message's key, the folder the copy is in and its uid there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Copy {
    pub key: MessageKey,
    pub folder: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub uid: i64,
}

/// A row a command files: its copy, and whether the row stands for its whole conversation in its folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Marked {
    #[serde(flatten)]
    pub copy: Copy,
    #[serde(default)]
    pub whole: bool,
}

/// Where a filing verb sends mail: its account's Archive, its Trash, or its Junk, which says the sender is unwanted
/// and so takes one message, never a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Filing {
    Archive,
    Trash,
    Junk,
}

impl Filing {
    pub const ALL: [Filing; 3] = [Filing::Archive, Filing::Trash, Filing::Junk];

    /// The verb's word, as the command names it.
    pub fn word(self) -> &'static str {
        match self {
            Filing::Archive => "archive",
            Filing::Trash => "trash",
            Filing::Junk => "junk",
        }
    }

    pub fn from_word(word: &str) -> Option<Filing> {
        Filing::ALL.into_iter().find(|f| f.word() == word)
    }
}

/// The marks a command sets or takes off a copy: read, and starred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Flag {
    Flagged,
    Seen,
}

impl Flag {
    pub const ALL: [Flag; 2] = [Flag::Flagged, Flag::Seen];

    pub fn word(self) -> &'static str {
        match self {
            Flag::Flagged => "flagged",
            Flag::Seen => "seen",
        }
    }

    pub fn from_word(word: &str) -> Option<Flag> {
        Flag::ALL.into_iter().find(|f| f.word() == word)
    }
}

/// When snoozed mail wakes, in the person's own zone: later today, tomorrow morning, the weekend or next week.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Preset {
    LaterToday,
    Tomorrow,
    Weekend,
    NextWeek,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::LaterToday, Preset::Tomorrow, Preset::Weekend, Preset::NextWeek];

    pub fn word(self) -> &'static str {
        match self {
            Preset::LaterToday => "later_today",
            Preset::Tomorrow => "tomorrow",
            Preset::Weekend => "weekend",
            Preset::NextWeek => "next_week",
        }
    }

    pub fn from_word(word: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.word() == word)
    }
}

/// A time snoozed mail wakes at: seconds since 1970 UTC, or a time as text (ISO 8601, read in the person's zone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Until {
    Seconds(#[cfg_attr(feature = "ts", ts(type = "number"))] i64),
    Text(String),
}

/// When a snooze wakes: a preset, or a time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum When {
    Preset(Preset),
    Until(Until),
}

/// What a snooze is about: a whole conversation, by its account and thread, or the copies a shell names (one, or
/// those a person marked).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Snoozed {
    Thread { account: String, thread_id: String },
    Copies { copies: Vec<Copy> },
}

/// A conversation as a shell names it: by its account and thread, or by a copy of one of its messages, for a shell that
/// shows the message alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Conversation {
    Thread { account: String, thread_id: String },
    Of(Copy),
}

/// A change a shell asks of a person's mail. The core answers one that files, moves or asks again once it is accepted,
/// and what becomes of it on the mail's server reaches the shell as its lists change. An `undo` answers once it was
/// carried out, saying what went back and what didn't, and a `discard_change` once the change is withdrawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Command {
    /// File the rows by a verb, as one: one Undo puts back all of them, `undo_group` naming it.
    File {
        verb: Filing,
        rows: Vec<Marked>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        undo_group: Option<String>,
    },
    /// Move the rows, all of one account, to a folder of that account's a person picked, as `File` files them.
    Move {
        to: String,
        rows: Vec<Marked>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        undo_group: Option<String>,
    },
    /// Set a mark on a copy, or take it off.
    Flag {
        #[serde(flatten)]
        copy: Copy,
        flag: Flag,
        on: bool,
    },
    /// Hide mail until it wakes.
    Snooze {
        #[serde(flatten)]
        about: Snoozed,
        #[serde(flatten)]
        when: When,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        undo_group: Option<String>,
    },
    /// Wake snoozed mail now.
    Unsnooze {
        #[serde(flatten)]
        about: Snoozed,
    },
    /// Silence a conversation: its mail is read as it comes, and it leaves the Inbox.
    Mute {
        #[serde(flatten)]
        about: Conversation,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        undo_group: Option<String>,
    },
    /// Let a muted conversation speak again.
    Unmute {
        #[serde(flatten)]
        about: Conversation,
    },
    /// Put a conversation in the stack to reply to later (`on`), or take it off: done with.
    ReplyLater {
        #[serde(flatten)]
        about: Conversation,
        on: bool,
    },
    /// Wait on a conversation's answer no more, or be reminded of it: nothing starts another reminder of it.
    DismissFollowUp {
        #[serde(flatten)]
        about: Conversation,
    },
    /// Take back what `undo_group` of an earlier command named, or with no `group` the last thing done that can be.
    /// Filing, moving, a snooze and a mute can; a mark, waking, unmuting, putting aside and waiting no more can't, and
    /// an `undo` after one of those takes back what was done before it.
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
