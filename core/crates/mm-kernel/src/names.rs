//! How mail is named, by a shell to the core and by one context to another: a message by its key, a copy of it by the
//! folder it is in and its uid there, a conversation by its account and its thread, and a list's row by the copy it is
//! and the conversation it stands for. None of them is a row number, which a move or a resync changes and which never
//! leaves the core.

use serde::{Deserialize, Serialize};

/// A message's durable name, `message_identity.key`. It survives a move and a resync, which a row number does
/// not, so a row number never leaves the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export, type = "number"))]
pub struct MessageKey(pub i64);

/// A copy of a message: the message's key, the folder the copy is in and its uid there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MessageCopy {
    pub key: MessageKey,
    pub folder: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub uid: i64,
}

/// A conversation, by its account and its thread there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MailConversation {
    pub account: String,
    pub thread_id: String,
}

/// A row of a list: its copy, and the conversation it stands for, where it stands for a whole one as a row of a list
/// grouped by conversation does. The conversation is the one its message is in when the core reads this, as mail that
/// arrived since may have joined it to another; the name here is for when that message has gone.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RowName {
    pub copy: MessageCopy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub conversation: Option<MailConversation>,
}

impl MessageCopy {
    pub fn new(key: i64, folder: impl Into<String>, uid: i64) -> MessageCopy {
        MessageCopy { key: MessageKey(key), folder: folder.into(), uid }
    }
}

/// A row that stands for its own message alone.
impl From<MessageCopy> for RowName {
    fn from(copy: MessageCopy) -> RowName {
        RowName { copy, conversation: None }
    }
}
