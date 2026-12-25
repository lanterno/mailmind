//! A follow-up: a thread that waits on someone, and how long it may, and the use cases over them: the minute's
//! round, a dismissal, Reply Later and who you wait on.
//!
//! A thread has at most one, kept by account and thread id, live or not. Its kind says who owes what: `sent` (you
//! wrote and they haven't answered), `received` (they wrote and you haven't) or `replylater` (you pinned it to
//! answer). It is `pending`, then `due`, unless a person has `dismissed` it, and a dismissed one stays so. The round's
//! rules run as SQL over every thread at once, in the store.

use std::sync::Arc;

use mm_kernel::RowName;
use mm_kernel::errors::Failure;
use mm_kernel::log;
use mm_kernel::seams::Clock;
use serde_json::{Value, json};

use crate::events::AttentionEvent;
use crate::ports::{Accounts, AttentionBook, Events, FollowUpChange, WaitingRow};
use crate::snoozing::Snoozing;
use crate::threads::{Conversations, Taken, Threads};

/// The grace before a sent-no-reply or unanswered thread surfaces as Waiting, in days.
pub const GRACE_DAYS: i64 = 3;
/// How long a received nudge nags, in days: a reply from another client is invisible here.
pub const EXPIRE_DAYS: i64 = 14;
const DAY: i64 = 86_400;

pub const SENT: &str = "sent";
pub const REPLY_LATER: &str = "replylater";
pub const PENDING: &str = "pending";
pub const DUE: &str = "due";
pub const DISMISSED: &str = "dismissed";

pub fn days_before(now: i64, days: i64) -> i64 {
    now - days * DAY
}

/// One thread's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowUp {
    pub kind: String,
    pub state: String,
    pub first_sent_ts: Option<i64>,
    pub last_msg_ts: Option<i64>,
    pub due_ts: Option<i64>,
    pub created_at: Option<String>,
    pub resolved_at: Option<String>,
}

/// The thread pinned to Reply Later. That supersedes any nudge, and re-activates a dismissal, which only a person
/// asking may. What it says of when a send went out and came due stays.
pub fn pinned(current: Option<FollowUp>, last_msg_ts: Option<i64>, when: &str) -> FollowUp {
    let base = current.unwrap_or(FollowUp {
        kind: REPLY_LATER.to_owned(),
        state: DUE.to_owned(),
        first_sent_ts: None,
        last_msg_ts: None,
        due_ts: None,
        created_at: None,
        resolved_at: None,
    });
    FollowUp {
        kind: REPLY_LATER.to_owned(),
        state: DUE.to_owned(),
        last_msg_ts,
        created_at: Some(when.to_owned()),
        resolved_at: None,
        ..base
    }
}

/// A person dismissed it. The row stays, so that nothing starts another on this thread. With none, nothing to write.
pub fn dismissed(current: Option<FollowUp>, when: &str) -> Option<FollowUp> {
    current.map(|f| FollowUp { state: DISMISSED.to_owned(), resolved_at: Some(when.to_owned()), ..f })
}

/// The thread taken off Reply Later: a person is done with it as it stands, its last message at `last_msg_ts`. The row
/// stays, so that no nudge about what it was pinned for starts in its place. None where there is no pin to take off: a
/// nudge on the thread isn't the stack's to take.
pub fn unpinned(current: Option<FollowUp>, last_msg_ts: Option<i64>, when: &str) -> Option<FollowUp> {
    let pin = current.filter(|f| f.kind == REPLY_LATER)?;
    dismissed(Some(pin), when).map(|f| FollowUp { last_msg_ts, ..f })
}

/// Whether it is a pin a person is done with. What is new on its thread since, mail that comes or a send, may start
/// another, as on a thread with none.
pub fn is_over(f: &FollowUp) -> bool {
    f.kind == REPLY_LATER && f.state == DISMISSED
}

/// Whom a thread waits on, the first address its latest message went to, what about and since when.
pub fn waiting_item(r: &WaitingRow) -> Value {
    let subject = r.subject.as_deref().filter(|s| !s.is_empty()).unwrap_or("(no subject)");
    let to = r.recipients.as_deref().unwrap_or_default().split(',').next().unwrap_or_default();
    json!({
        "key": r.key, "folder": r.folder, "uid": r.uid, "account": r.account, "to": mm_kernel::text::strip(to),
        "subject": subject, "ts": r.ts,
    })
}

#[derive(Debug)]
pub struct FollowUps {
    book: Arc<dyn AttentionBook>,
    threads: Threads,
    accounts: Arc<dyn Accounts>,
    events: Arc<dyn Events>,
    clock: Arc<dyn Clock>,
}

impl FollowUps {
    pub fn new(
        book: Arc<dyn AttentionBook>,
        accounts: Arc<dyn Accounts>,
        events: Arc<dyn Events>,
        clock: Arc<dyn Clock>,
    ) -> FollowUps {
        FollowUps { threads: Threads::new(book.clone(), accounts.clone()), book, accounts, events, clock }
    }

    fn now_iso(&self) -> String {
        mm_kernel::when::iso(self.clock.now())
    }

    /// Resolve met commitments, expire stale ones, then promote and detect Waiting threads. The database alone, so it
    /// runs read-only too. Whether the due ones changed.
    pub fn tick(&self) -> Result<bool, Failure> {
        let mut accounts = self.accounts.emails()?;
        accounts.sort();
        accounts.dedup();
        let changed = self.book.follow_up_round(&accounts, self.clock.now().whole_seconds(), &self.now_iso())?;
        if changed {
            self.events.publish(AttentionEvent::FollowUpsChanged);
        }
        Ok(changed)
    }

    /// A reply marked `account`'s original answered, in the thread `answered` where it has one: what that met resolves
    /// now, not at the next minute's round, and the tabs hear it where the due ones changed. Whether they did.
    pub fn resolve(&self, account: &str, answered: Option<&str>) -> Result<bool, Failure> {
        let changed = self.book.resolve_follow_ups(account, answered)?;
        if changed {
            self.events.publish(AttentionEvent::FollowUpsChanged);
        }
        Ok(changed)
    }

    /// Wait on the conversations `rows` are in no more: nothing starts another follow-up of one (`dismissed`).
    pub fn dismiss(&self, rows: &[RowName]) -> Result<Taken, Failure> {
        let when = self.now_iso();
        self.change(rows, &mut |current, _| match dismissed(current, &when) {
            Some(f) => FollowUpChange::Settle(f),
            None => FollowUpChange::Nothing,
        })
    }

    /// Pin the conversations `rows` are in to the Reply Later stack, or with `on` false take them off it, done with.
    pub fn reply_later(&self, rows: &[RowName], on: bool) -> Result<Taken, Failure> {
        let when = self.now_iso();
        self.change(rows, &mut |current, last_ts| {
            if on {
                FollowUpChange::Put(pinned(current, last_ts, &when))
            } else {
                unpinned(current, last_ts, &when).map_or(FollowUpChange::Nothing, FollowUpChange::Put)
            }
        })
    }

    fn change(
        &self,
        rows: &[RowName],
        change: &mut dyn FnMut(Option<FollowUp>, Option<i64>) -> FollowUpChange,
    ) -> Result<Taken, Failure> {
        let Conversations { found, rows_failed } = self.threads.of(rows)?;
        self.book.follow_ups(&found, change)?;
        self.events.publish(AttentionEvent::FollowUpsChanged);
        Ok(Taken { count: found.len(), rows_failed, undoable: false })
    }

    /// Every account's sent threads still with no reply, the longest wait first.
    pub fn waiting_on_others(&self) -> Result<Value, Failure> {
        let accounts = self.accounts.emails()?;
        let rows = self.book.waiting_on_others(&accounts, 100)?;
        Ok(json!({"ok": true, "items": rows.iter().map(waiting_item).collect::<Vec<_>>()}))
    }
}

/// What a failure is called in a log line: a fault's class, or what kind of refusal, never its words.
fn class(failure: &Failure) -> &'static str {
    match failure {
        Failure::Fault(fault) => fault.class,
        Failure::Problem(_) => "Problem",
    }
}

/// The job that runs every minute: due snoozes woken, then the follow-ups brought up to date, one step failing not
/// stopping the other. The database alone, so it runs read-only too.
pub fn clocked_round(snoozing: &Snoozing, follow_ups: &FollowUps) {
    if let Err(failure) = snoozing.wake_due() {
        log::warning("snooze", "tick error", &[], Some(class(&failure)));
    }
    if let Err(failure) = follow_ups.tick() {
        log::warning("followup", "tick error", &[], Some(class(&failure)));
    }
}
