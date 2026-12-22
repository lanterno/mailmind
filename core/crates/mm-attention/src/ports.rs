//! What Attention's use cases need of the world: its own tables, the rows of the messages it names, the accounts and
//! the undo stack, written in the block of the change it takes back. Each `AttentionBook` call is one block of the database.

use std::fmt;

use mm_kernel::errors::Fault;
use mm_kernel::seams::Moment;
use mm_kernel::{MailConversation, RowName};
use serde_json::Value;

use crate::events::AttentionEvent;
use crate::followups::FollowUp;
use crate::snoozing::Restoration;

/// A message's row as Attention reads one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub pk: i64,
    pub account: String,
    pub thread_id: Option<String>,
    pub key: Option<i64>,
    pub folder: String,
    pub seen: bool,
    /// When `snoozes` says it wakes, if it is snoozed.
    pub snooze_until: Option<i64>,
}

/// A copy of a message by what outlives its row: the message's key and its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub key: Option<i64>,
    pub folder: String,
}

/// The messages rows named, each once, as their rows were before what was asked of them; and how many of the rows named
/// none that is there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub messages: Vec<Message>,
    pub rows_failed: usize,
}

/// A conversation muted, and what it held: its unread members, which the mute marked read, and one member whichever,
/// which can say later which conversation this has become.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuteFound {
    pub conversation: MailConversation,
    pub unread: Vec<Copy>,
    pub member: Option<Copy>,
}

/// A task and the copy its message has now, none where it has gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub id: i64,
    pub account: String,
    pub key: Option<i64>,
    pub title: String,
    pub due: Option<String>,
    pub done_at: Option<String>,
    pub folder: Option<String>,
    pub uid: Option<i64>,
    pub thread_id: Option<String>,
    pub subject: Option<String>,
    pub from_name: Option<String>,
    pub from_addr: Option<String>,
}

/// A thread waiting on someone, by its latest message.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingRow {
    pub key: Option<i64>,
    pub folder: String,
    pub uid: Option<i64>,
    pub from_name: Option<String>,
    pub from_addr: Option<String>,
    pub subject: Option<String>,
    pub date_iso: Option<String>,
    pub snippet: Option<String>,
    pub seen: bool,
    pub flagged: bool,
    pub has_attach: bool,
    pub is_junk: bool,
    pub bucket: Option<String>,
    pub thread_id: Option<String>,
    pub ts: Option<i64>,
    pub thread_count: i64,
    pub account: String,
    pub kind: String,
    pub first_sent: Option<i64>,
    pub recipients: Option<String>,
}

/// Snoozes, mutes, follow-ups and tasks.
pub trait AttentionBook: Send + Sync + fmt::Debug {
    /// The conversation each of `rows` is in, in their order: the one its message is in now, wherever that message is,
    /// as mail that arrived since may have joined it to another; where the message has gone, the one the row names,
    /// while any of that is here. None for a row of neither.
    fn conversations(&self, rows: &[RowName]) -> Result<Vec<Option<MailConversation>>, Fault>;

    /// Snooze until `until` the messages `rows` name: a row's copy, or where it stands for a conversation all of that,
    /// in every folder. Each message once, as its row was before. Where any was named, the entry `undo` makes of them
    /// goes on the undo stack in the same block (`SnoozeUndo`): a snooze never stands without the entry that takes it
    /// back, nor an entry without its snooze, whatever stops the process or the write between them.
    fn snooze(&self, rows: &[RowName], until: i64, undo: &SnoozeUndo<'_>) -> Result<Named, Fault>;
    /// Wake the messages `rows` name now, as `snooze` names them.
    fn unsnooze(&self, rows: &[RowName]) -> Result<Named, Fault>;
    /// Every snooze come due by `now` ended: the rows it brings back, as they were. One with no copy left in its
    /// folder ends too, bringing nothing. What comes back read comes back unread, here and on its server, as a flag
    /// change queued in the same block (`wake:<pk>:<now>`, at `when`), or the next sync that read its flags would
    /// take that back; with `queue` false (a read-only process), unread here alone, with nothing queued. Whether a
    /// change was queued.
    fn wake_due(&self, now: i64, when: &str, queue: bool) -> Result<(Vec<Message>, bool), Fault>;
    /// Undo of a snooze: each message found again where it was, waking when it did before, or not snoozed.
    fn restore_snoozes(&self, restored: &[Restoration]) -> Result<(), Fault>;

    /// Mute those of `conversations` that aren't muted already, and what each of them held. Their unread members are
    /// marked read, here and on their server, as flag changes queued in the same block (`mute:<pk>:<when>`), and the
    /// entries `undo` makes of what they held go on the undo stack in that block too (`MuteUndo`), as one thing to take
    /// back: a mute never stands without the entry that takes it back, nor an entry without its mute.
    fn mute(
        &self,
        conversations: &[MailConversation],
        when: &str,
        undo: &MuteUndo<'_>,
    ) -> Result<Vec<MuteFound>, Fault>;
    fn unmute(&self, conversations: &[MailConversation]) -> Result<(), Fault>;
    /// Undo of a mute, in one block: the thread unmuted, and the one its `member` is in now, a merge having moved
    /// the mute there; and each of `marked` still there unread again, here and on its server (`unmute:<pk>:<when>`).
    /// Whether a change was queued.
    fn unmute_reversed(
        &self,
        account: &str,
        thread_id: &str,
        member: Option<&Copy>,
        marked: &[Copy],
        when: &str,
    ) -> Result<bool, Fault>;

    /// Change the follow-up of each of `conversations`: `change` is given it as it stands, with when the conversation's
    /// latest message came, and says what it becomes.
    fn follow_ups(
        &self,
        conversations: &[MailConversation],
        change: &mut dyn FnMut(Option<FollowUp>, Option<i64>) -> FollowUpChange,
    ) -> Result<(), Fault>;
    /// The minute's round over every thread: resolve, expire, promote and detect, for `accounts`, at `now`. Whether the
    /// due ones changed, a swap included.
    fn follow_up_round(&self, accounts: &[String], now: i64, when: &str) -> Result<bool, Fault>;
    /// What an answer met on `account`'s threads resolved, and nothing else of the round: whether the due ones changed.
    /// The thread `answered` was replied to just now, whichever of its messages the reply answers, so what waited on a
    /// reply there is met.
    fn resolve_follow_ups(&self, account: &str, answered: Option<&str>) -> Result<bool, Fault>;
    /// Each sent thread of `accounts` still with no reply, the longest wait first, at most `limit`.
    fn waiting_on_others(&self, accounts: &[String], limit: i64) -> Result<Vec<WaitingRow>, Fault>;

    /// A task from message `pk`, by its account, key and folder, or None where it has no row or no key.
    fn add_task(&self, pk: i64, title: &str, due: Option<&str>, when: &str) -> Result<Option<TaskRow>, Fault>;
    fn tasks(&self) -> Result<Vec<TaskRow>, Fault>;
    /// Whether the task was there.
    fn set_task_done(&self, id: i64, done_at: Option<&str>) -> Result<bool, Fault>;
    fn remove_task(&self, id: i64) -> Result<bool, Fault>;
}

/// What a follow-up becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FollowUpChange {
    Nothing,
    Put(FollowUp),
    /// Only its state and when it was resolved change.
    Settle(FollowUp),
    Delete,
}

/// The accounts the app may use, by address.
pub trait Accounts: Send + Sync + fmt::Debug {
    fn emails(&self) -> Result<Vec<String>, Fault>;
}

/// What a change puts on the undo stack, in the block that makes the change: the entry `entry` makes of what the
/// change did, gathered under `group`, at `now`.
pub struct UndoWith<'a, T: ?Sized> {
    pub entry: &'a dyn Fn(&T) -> Value,
    pub group: &'a str,
    pub now: Moment,
}

impl<T: ?Sized> Clone for UndoWith<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: ?Sized> std::marker::Copy for UndoWith<'_, T> {}

impl<T: ?Sized> fmt::Debug for UndoWith<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UndoWith").field("group", &self.group).field("now", &self.now).finish_non_exhaustive()
    }
}

/// What a snooze puts on the undo stack, in the block that hides its mail: the entry made of the messages as they were.
pub type SnoozeUndo<'a> = UndoWith<'a, [Message]>;

/// What a mute puts on the undo stack, in the block that mutes its conversations: the entry made of each.
pub type MuteUndo<'a> = UndoWith<'a, MuteFound>;

/// The Mailbox's queue, which carries a flag change to its mail server (`Messages.flags_queued`). The change itself
/// is queued in the block that decided it (`AttentionBook`).
pub trait Flags: Send + Sync + fmt::Debug {
    /// Flag changes were queued: the queue's worker starts on them now, and the tray shows them.
    fn flags_queued(&self);
}

/// Who hears what Attention did, once it has committed.
pub trait Events: Send + Sync + fmt::Debug {
    fn publish(&self, event: AttentionEvent);
}
