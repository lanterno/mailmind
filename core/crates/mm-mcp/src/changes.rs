//! What programs change: the drafts they write, the messages they mark and those they file, each recorded, held to so
//! many an hour, and undone by the person.
//!
//! A program writes drafts and nothing sends them: one waits in Drafts until the person sends it themselves. It may
//! change or delete a draft it wrote, and only for as long as the person hasn't changed it: from then on it is theirs.
//!
//! A change is recorded before it is made, under a number, and the draft carries that number (`key`): the one it was
//! first saved by, and the one that saved it last. So the record and the draft can't come apart, whatever stops in
//! between, and nothing of what the draft says is kept in the record.
//!
//! A message marked is recorded with the flags it was given, and only those it didn't have. What undoing would put back
//! is read from the message as it is: a flag that is another by then was changed by somebody else, and stays. A mark
//! undone, or made again by a later change, is over: the same flag seen on the message since isn't this change's.
//!
//! A message filed is moved by a command of the mailbox's own, which carries the change's key as a draft does. What can
//! be put back is read from that command: not a message that went somewhere else since.

use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when;

use crate::consumers::Consumer;
use crate::ports::{
    ChangeRecord, Changed, DraftBox, DraftNow, Header, Letter, Made, Mark, MarkBox, Marked, Move, MoveBox, NewChange,
    Saved, Target,
};

/// The most changes one program may make in an hour, each message it marks or files one.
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
pub const MARK: &str = "mark";
pub const MOVE: &str = "move";

/// What each key begins with.
pub const KEY: &str = "mcp:";

/// What a draft carries of the change numbered `id`.
pub fn key(id: i64) -> String {
    format!("{KEY}{id}")
}

const CHANGED: &str = "the person has changed this draft since, so it is theirs now: write another if one is needed";
const NOT_ITS_OWN: &str = "there is no such draft of yours: it was sent or deleted, or you didn't write it";
const READ_ONLY: &str = "this MailMind only reads mail: it writes no draft, and marks and moves nothing";
/// The same, to the person.
const UNDOES_NOTHING: &str = "This MailMind only reads mail, so it can\u{2019}t undo this.";

/// What a change made, against what is there now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// As the program left it; for messages marked or filed, one of them at least.
    Kept,
    /// Somebody has changed it since: the person, or an undo.
    Changed,
    /// There no more.
    Gone,
}

impl Standing {
    pub fn word(self) -> &'static str {
        match self {
            Standing::Kept => "kept",
            Standing::Changed => "changed",
            Standing::Gone => "gone",
        }
    }
}

/// A change as the person is shown it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub change: Changed,
    pub standing: Standing,
    /// It can be undone here and now: it is recent, what it made is as the program left it, and this process changes mail.
    pub undoable: bool,
}

/// Where a program's changes are made, in a process that changes mail.
#[derive(Clone, Debug)]
pub struct Hands {
    pub drafts: Arc<dyn DraftBox>,
    pub marks: Arc<dyn MarkBox>,
    pub moves: Arc<dyn MoveBox>,
}

/// The programs' changes: made, listed and undone.
pub struct Changes {
    record: Arc<dyn ChangeRecord>,
    /// None in a process that changes no mail.
    hands: Option<Hands>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Changes").field("writes", &self.hands.is_some()).finish_non_exhaustive()
    }
}

impl Changes {
    pub fn new(record: Arc<dyn ChangeRecord>, hands: Option<Hands>, clock: Arc<dyn Clock>) -> Changes {
        Changes { record, hands, clock }
    }

    /// Whether this process changes mail at all.
    pub fn writes(&self) -> bool {
        self.hands.is_some()
    }

    /// Refuse, where it changes none.
    pub fn writing(&self) -> Result<(), Failure> {
        self.hands().map(drop)
    }

    fn hands(&self) -> Result<&Hands, Failure> {
        Ok(self.hands.as_ref().ok_or_else(|| Problem::refused(READ_ONLY))?)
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

    /// Make `changes`, recorded first: those that aren't made leave no record.
    fn made<T>(
        &self,
        changes: &[NewChange<'_>],
        change: impl FnOnce(&[i64]) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let (hour, oldest) = (self.ago(3600), self.ago(KEPT_FOR));
        let Some(ids) = self.record.begin(changes, &hour, MOST_AN_HOUR, &oldest)? else {
            let said =
                format!("you may make {MOST_AN_HOUR} changes in an hour, and this would be more: wait, then go on");
            return Err(Problem::new(Kind::Busy, said).into());
        };
        let made = change(&ids);
        if made.is_err() {
            ids.iter().try_for_each(|id| self.record.not_made(*id))?;
        }
        made
    }

    /// Change a draft of `account`, under the key its record gives it.
    fn draft<T>(
        &self,
        consumer: &Consumer,
        kind: &str,
        account: &str,
        origin: Option<i64>,
        change: impl FnOnce(&str) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let (program, name, at) = (consumer.id.as_str(), consumer.name.as_str(), &self.ago(0));
        let one = NewChange { program, name, kind, account, origin, mark: None, moved: None, at };
        self.made(&[one], |ids| change(&key(*ids.first().ok_or(Fault::new("NoChange"))?)))
    }

    /// Save `letter` as a new draft, or in the place of the draft `over`, which is replaced whole.
    pub fn write(
        &self,
        consumer: &Consumer,
        accounts: &[String],
        letter: &Letter,
        over: Option<i64>,
    ) -> Result<Saved, Failure> {
        let drafts = &self.hands()?.drafts;
        let over = over.map(|id| self.its_own(consumer, accounts, id)).transpose()?;
        if letter.answers.is_none() && over.as_ref().is_some_and(|draft| draft.answers) {
            let said = "this draft answers a message: give its number in reply_to again, or the answer stops being one";
            return Err(Problem::refused(said).into());
        }
        let origin = over.as_ref().map(|draft| draft.origin);
        self.draft(consumer, DRAFT, &letter.account, origin, |key| drafts.save(letter, over.as_ref(), key))
    }

    /// Delete the draft `id`, which `consumer` wrote.
    pub fn delete(&self, consumer: &Consumer, accounts: &[String], id: i64) -> Result<(), Failure> {
        let drafts = &self.hands()?.drafts;
        let draft = self.its_own(consumer, accounts, id)?;
        self.draft(consumer, DRAFT_DELETED, &draft.account, Some(draft.origin), |_| {
            drafts.discard(draft.id, draft.version)
        })
    }

    /// Mark these messages read or not, starred or not, for `consumer`: the keys of those it changed. One that is so
    /// already is left, and isn't counted among what the program changed.
    pub fn mark(
        &self,
        consumer: &Consumer,
        messages: &[Header],
        read: Option<bool>,
        starred: Option<bool>,
    ) -> Result<Vec<i64>, Failure> {
        let hands = self.hands()?;
        let marks: Vec<Mark> = messages
            .iter()
            .map(|one| Mark {
                account: one.account.clone(),
                message: one.key,
                read: read.filter(|read| *read != one.seen),
                starred: starred.filter(|starred| *starred != one.flagged),
            })
            .filter(|mark| mark.read.is_some() || mark.starred.is_some())
            .collect();
        if marks.is_empty() {
            return Ok(Vec::new());
        }
        let (program, name, at) = (consumer.id.as_str(), consumer.name.as_str(), &self.ago(0));
        let each: Vec<NewChange<'_>> = marks
            .iter()
            .map(|one| NewChange {
                program,
                name,
                kind: MARK,
                account: &one.account,
                origin: None,
                mark: Some(one),
                moved: None,
                at,
            })
            .collect();
        self.made(&each, |_| hands.marks.mark(&marks))?;
        Ok(marks.iter().map(|mark| mark.message).collect())
    }

    /// Archive these messages for `consumer`, or move them to the folder `to`: the keys of those that went. Each left
    /// out was moved by somebody else meanwhile, and isn't counted among what the program changed.
    pub fn file(&self, consumer: &Consumer, moves: &[Move], to: Target<'_>) -> Result<Vec<i64>, Failure> {
        let hands = self.hands()?;
        if moves.is_empty() {
            return Ok(Vec::new());
        }
        let (program, name, at) = (consumer.id.as_str(), consumer.name.as_str(), &self.ago(0));
        let called = to.map(|folder| folder.called.as_str());
        let each: Vec<NewChange<'_>> = moves
            .iter()
            .map(|one| NewChange {
                program,
                name,
                kind: MOVE,
                account: &one.account,
                origin: None,
                mark: None,
                moved: Some((one, called)),
                at,
            })
            .collect();
        let (ids, went) = self.made(&each, |ids| {
            let carrying: Vec<(&Move, String)> = moves.iter().zip(ids.iter().map(|id| key(*id))).collect();
            Ok((ids.to_vec(), hands.moves.file(&carrying, to)?))
        })?;
        let mut filed = Vec::new();
        for ((one, id), went) in moves.iter().zip(ids).zip(went) {
            if went { filed.push(one.message) } else { self.record.not_made(id)? }
        }
        Ok(filed)
    }

    /// What programs changed, the newest first: a draft once however often it was saved, and messages marked or filed
    /// together once, however many.
    pub fn listed(&self) -> Result<Vec<Shown>, Fault> {
        let recent = self.ago(UNDONE_FOR);
        let changes = self.record.changes(&self.ago(KEPT_FOR), LISTED)?;
        let here = self.writes();
        let shown = |change: Changed| {
            let standing = standing(&change.made);
            Shown { undoable: here && standing == Standing::Kept && change.at >= recent, standing, change }
        };
        Ok(changes.into_iter().map(shown).collect())
    }

    /// Undo the change numbered `id`, for the person: the draft it wrote is deleted, and each message it marked or
    /// filed is as it was, but for what they have changed since.
    pub fn undo(&self, id: i64) -> Result<(), Failure> {
        let hands = self.hands.as_ref().ok_or_else(|| Problem::refused(UNDOES_NOTHING))?;
        let change = self.record.numbered(id)?;
        let change = change.ok_or_else(|| Problem::not_found("That change is no longer listed."))?;
        let standing = standing(&change.made);
        let refused = match (standing, &change.made) {
            (Standing::Gone, Made::Draft(_)) => Some((Kind::NotFound, "That draft is no longer there.")),
            (Standing::Gone, _) => Some((Kind::NotFound, "Those messages are no longer there.")),
            (Standing::Changed, Made::Draft(_)) => Some((
                Kind::Conflict,
                "You have changed this draft since. Delete it from Drafts if you don\u{2019}t want it.",
            )),
            (Standing::Changed, Made::Marks(_)) => {
                Some((Kind::Conflict, "There is nothing left to undo: the messages have been marked again since."))
            }
            (Standing::Changed, Made::Moves { .. }) => {
                Some((Kind::Conflict, "There is nothing left to undo: the messages aren\u{2019}t where it put them."))
            }
            (Standing::Kept, _) if change.at >= self.ago(UNDONE_FOR) => None,
            (Standing::Kept, Made::Draft(_)) => Some((
                Kind::Conflict,
                "This was more than a day ago. Delete the draft from Drafts if you don\u{2019}t want it.",
            )),
            (Standing::Kept, Made::Marks(_)) => Some((
                Kind::Conflict,
                "This was more than a day ago. Mark the messages yourself if you want them back.",
            )),
            (Standing::Kept, Made::Moves { .. }) => Some((
                Kind::Conflict,
                "This was more than a day ago. Move the messages yourself if you want them back.",
            )),
        };
        if let Some((kind, said)) = refused {
            return Err(Problem::new(kind, said).into());
        }
        match change.made {
            Made::Draft(Some(draft)) => hands.drafts.discard(draft.id, draft.version),
            Made::Draft(None) => Ok(()),
            Made::Marks(marks) => {
                hands.marks.mark(&marks.iter().filter_map(back).collect::<Vec<_>>())?;
                // One on its way out isn't put back yet, and is still to undo once it has arrived.
                let here = |one: &&Marked| one.now.as_ref().is_some_and(|now| !now.leaving);
                let over: Vec<i64> = marks.iter().filter(here).map(|one| one.mark.message).collect();
                Ok(self.record.undone(id, &over)?)
            }
            Made::Moves { each, .. } => {
                let commands: Vec<i64> = each.iter().filter_map(|one| one.command).collect();
                let back = hands.moves.back(&commands)?;
                if back == commands.len() {
                    return Ok(());
                }
                // Those are listed as they stand, and can be asked again.
                let said = if back == 0 {
                    "Nothing was put back: the mail server can\u{2019}t be reached, or the messages have moved since."
                        .to_owned()
                } else {
                    format!(
                        "{back} of {} were put back. The rest may have moved since, or the mail server can\u{2019}t be \
                         reached: try again, or move them yourself.",
                        commands.len()
                    )
                };
                Err(Problem::new(Kind::Conflict, said).into())
            }
        }
    }
}

/// What puts a message back as it was before it was marked: each flag that stands and is still as the program left it.
/// None where nothing is, and for a message on its way out, whose move would be in the way.
fn back(marked: &Marked) -> Option<Mark> {
    let now = marked.now.as_ref().filter(|now| !now.leaving)?;
    let (reads, stars) = marked.stands;
    let read = marked.mark.read.filter(|read| reads && *read == now.read).map(|read| !read);
    let starred = marked.mark.starred.filter(|starred| stars && *starred == now.starred).map(|starred| !starred);
    (read.is_some() || starred.is_some()).then(|| Mark { read, starred, ..marked.mark.clone() })
}

fn standing(made: &Made) -> Standing {
    match made {
        Made::Draft(None) => Standing::Gone,
        Made::Draft(Some(draft)) if draft.changed => Standing::Changed,
        Made::Draft(Some(_)) => Standing::Kept,
        Made::Marks(marks) if marks.iter().any(|one| back(one).is_some()) => Standing::Kept,
        Made::Marks(marks) if marks.iter().any(|one| one.now.is_some()) => Standing::Changed,
        Made::Marks(_) => Standing::Gone,
        // Where a message is that is in no folder MailMind reads can't be told from one that is gone.
        Made::Moves { each, .. } if each.iter().any(|one| one.command.is_some()) => Standing::Kept,
        Made::Moves { .. } => Standing::Changed,
    }
}
