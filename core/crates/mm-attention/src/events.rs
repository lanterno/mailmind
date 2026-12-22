//! What happens to a snooze, a mute, a follow-up or a task, said once it has committed. The program hears each
//! through the `Events` port: it tells the open tabs and moves the counts it keeps.

/// What Attention says happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttentionEvent {
    /// A person hid mail until later, or brought some back before its time.
    SnoozesChanged,
    /// These many came back on time, in these accounts, each named once, in order.
    SnoozeWoke { count: usize, accounts: Vec<String> },
    /// A person muted conversations, or unmuted some.
    MutesChanged,
    /// Which conversations wait on someone changed: the minute's round, or a reply, found some due or answered (a swap
    /// included), or a person put some aside to reply to later, took some off that stack, or waits on them no more.
    FollowUpsChanged,
    /// A task someone confirmed was added, marked or removed.
    TasksChanged,
}
