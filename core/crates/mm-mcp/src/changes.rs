//! What programs change: the drafts they write, each recorded, held to so many an hour, and undone by the person.
//!
//! A program writes drafts and nothing sends them: one waits in Drafts until the person sends it themselves. It may
//! change or delete a draft it wrote, and only for as long as the person hasn't changed it: from then on it is theirs.
//!
//! A change is recorded before it is made, under a number, and the draft carries that number (`key`): the one it was
//! first saved by, and the one that saved it last. So the record and the draft can't come apart, whatever stops in
//! between, and nothing of what the draft says is kept in the record.

use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when;

use crate::consumers::Consumer;
use crate::ports::{ChangeRecord, Changed, DraftBox, DraftNow, Letter, NewChange, Saved};

/// The most changes one program may make in an hour.
pub const MOST_AN_HOUR: usize = 200;
/// How long a change may be undone, as the app's own Undo: a day.
const UNDONE_FOR: i64 = 24 * 3600;
/// How long a change is listed. The record of a draft that is still there is kept for as long as it is.
const KEPT_FOR: i64 = 30 * 24 * 3600;
/// The most changes listed, the newest.
const LISTED: usize = 100;

/// What a change was, as its record names it.
pub const DRAFT: &str = "draft";
pub const DRAFT_DELETED: &str = "draft_deleted";

/// What each key begins with.
pub const KEY: &str = "mcp:";

/// What a draft carries of the change numbered `id`.
pub fn key(id: i64) -> String {
    format!("{KEY}{id}")
}

const CHANGED: &str = "the person has changed this draft since, so it is theirs now: write another if one is needed";
const NOT_ITS_OWN: &str = "there is no such draft of yours: it was sent or deleted, or you didn't write it";
const READ_ONLY: &str = "this MailMind only reads mail: it writes no draft";
/// The same, to the person.
const UNDOES_NOTHING: &str = "This MailMind only reads mail, so it can\u{2019}t delete the draft.";

/// A change as the person is shown it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub change: Changed,
    /// It can be undone here and now: it is recent, what it made is as the program left it, and this process changes mail.
    pub undoable: bool,
}

/// The programs' changes: made, listed and undone.
pub struct Changes {
    record: Arc<dyn ChangeRecord>,
    /// None in a process that changes no mail.
    drafts: Option<Arc<dyn DraftBox>>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Changes").field("writes", &self.drafts.is_some()).finish_non_exhaustive()
    }
}

impl Changes {
    pub fn new(record: Arc<dyn ChangeRecord>, drafts: Option<Arc<dyn DraftBox>>, clock: Arc<dyn Clock>) -> Changes {
        Changes { record, drafts, clock }
    }

    /// Whether this process writes drafts at all.
    pub fn writes(&self) -> bool {
        self.drafts.is_some()
    }

    fn drafts(&self) -> Result<&dyn DraftBox, Failure> {
        Ok(self.drafts.as_deref().ok_or_else(|| Problem::refused(READ_ONLY))?)
    }

    /// The moment `seconds` ago, as the record writes one.
    fn ago(&self, seconds: i64) -> String {
        when::iso(Moment::from_micros(self.clock.now().micros() - seconds * 1_000_000))
    }

    /// The draft `id`, where `consumer` wrote it, in one of `accounts`, and the person hasn't changed it since.
    fn its_own(&self, consumer: &Consumer, accounts: &[String], id: i64) -> Result<DraftNow, Failure> {
        let found = self.record.draft(&consumer.id, id)?.filter(|draft| accounts.contains(&draft.account));
        let draft = found.ok_or_else(|| Problem::not_found(NOT_ITS_OWN))?;
        if draft.changed { Err(Problem::new(Kind::Conflict, CHANGED).into()) } else { Ok(draft) }
    }

    /// Make a change, recorded first: one that isn't made leaves no record.
    fn made<T>(
        &self,
        consumer: &Consumer,
        kind: &str,
        account: &str,
        origin: Option<i64>,
        change: impl FnOnce(&str) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let (at, hour, oldest) = (when::iso(self.clock.now()), self.ago(3600), self.ago(KEPT_FOR));
        let new = NewChange { program: &consumer.id, name: &consumer.name, kind, account, origin, at: &at };
        let Some(id) = self.record.begin(&new, &hour, MOST_AN_HOUR, &oldest)? else {
            let said =
                format!("you have made {MOST_AN_HOUR} changes in an hour, the most there may be: wait, then go on");
            return Err(Problem::new(Kind::Busy, said).into());
        };
        let made = change(&key(id));
        if made.is_err() {
            self.record.not_made(id)?;
        }
        made
    }

    /// Save `letter` as a new draft, or in the place of the draft `over`, which is replaced whole.
    pub fn write(
        &self,
        consumer: &Consumer,
        accounts: &[String],
        letter: &Letter,
        over: Option<i64>,
    ) -> Result<Saved, Failure> {
        let drafts = self.drafts()?;
        let over = over.map(|id| self.its_own(consumer, accounts, id)).transpose()?;
        if letter.answers.is_none() && over.as_ref().is_some_and(|draft| draft.answers) {
            let said = "this draft answers a message: give its number in reply_to again, or the answer stops being one";
            return Err(Problem::refused(said).into());
        }
        let origin = over.as_ref().map(|draft| draft.origin);
        self.made(consumer, DRAFT, &letter.account, origin, |key| drafts.save(letter, over.as_ref(), key))
    }

    /// Delete the draft `id`, which `consumer` wrote.
    pub fn delete(&self, consumer: &Consumer, accounts: &[String], id: i64) -> Result<(), Failure> {
        let drafts = self.drafts()?;
        let draft = self.its_own(consumer, accounts, id)?;
        self.made(consumer, DRAFT_DELETED, &draft.account, Some(draft.origin), |_| {
            drafts.discard(draft.id, draft.version)
        })
    }

    /// What programs changed, the newest first, a draft once however often it was saved.
    pub fn listed(&self) -> Result<Vec<Shown>, Fault> {
        let recent = self.ago(UNDONE_FOR);
        let changes = self.record.changes(&self.ago(KEPT_FOR), LISTED)?;
        let here = self.writes();
        Ok(changes.into_iter().map(|change| Shown { undoable: here && undoable(&change, &recent), change }).collect())
    }

    /// Undo the change numbered `id`, for the person: the draft it wrote is deleted, unless they have changed it since.
    pub fn undo(&self, id: i64) -> Result<(), Failure> {
        let drafts = self.drafts.as_deref().ok_or_else(|| Problem::refused(UNDOES_NOTHING))?;
        let change = self.record.numbered(id)?;
        let Some((change, draft)) = change.and_then(|change| change.draft.clone().map(|draft| (change, draft))) else {
            return Err(Problem::not_found("That draft is no longer there.").into());
        };
        if draft.changed {
            let said = "You have changed this draft since. Delete it from Drafts if you don\u{2019}t want it.";
            return Err(Problem::new(Kind::Conflict, said).into());
        }
        if !undoable(&change, &self.ago(UNDONE_FOR)) {
            let said = "This was more than a day ago. Delete the draft from Drafts if you don\u{2019}t want it.";
            return Err(Problem::new(Kind::Conflict, said).into());
        }
        drafts.discard(draft.id, draft.version)
    }
}

fn undoable(change: &Changed, recent: &str) -> bool {
    change.at.as_str() >= recent && change.draft.as_ref().is_some_and(|draft| !draft.changed)
}
