//! Filing, moving and marking mail as a person asks, through the one command path (`MailCommands`), and what each
//! outcome answers. Mail is named by the rows it is asked of (`RowName`), one or many, each standing for a message or
//! for the whole of a conversation in its folder. A change of which nothing is there any more is NotFound, and one a
//! server won't have is told as an event: either way the mail is as it was. The tray's Retry and Discard of what is
//! waiting are here too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::events::Topic;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::{MessageCopy, RowName};
use serde_json::{Value, json};

use crate::command::{self, Accepted, Command, Outcome};
use crate::command_ports::{self, Tx};
use crate::commands::{CameTo, MailCommands, Told};
use crate::folders::Folders;
use crate::gates::{Gates, Priority, Refused, Wait, on_gate};
use crate::marks::By;
use crate::read_back::ReadsBack;
use crate::stats::LiveStats;
use crate::sync_ports::{Events, MailboxEvent};
use crate::undo;

const TAG: &str = "do";
/// What a message gone from where the request saw it is told.
pub const GONE: &str = "not found";

/// What became of one message a change was asked of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Went {
    /// Its server holds the change.
    Landed,
    /// The change is accepted and its try still to come, after the answer (`Filing::try_accepted`): what becomes of it
    /// is told as events.
    Accepted,
    /// The worker has it: its server can't be reached, or its account's gate stayed held.
    Queued,
    /// An Undo or a Discard took it back first.
    Cancelled,
    /// It won't happen (`Outcome::wont_happen`): the message is where it was, its marks as they were.
    Refused,
    /// There is no such message to change: it has gone, or is on its way out already.
    Gone,
}

/// One message filed, moved or marked: what became of it, and whether an Undo can take it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct One {
    went: Went,
    undoable: bool,
}

impl One {
    fn never(went: Went) -> One {
        One { went, undoable: false }
    }

    /// Whether the change was taken: it holds, or is on its way.
    fn taken(self) -> bool {
        !matches!(self.went, Went::Refused | Went::Gone)
    }
}

/// What became of the rows a person acted on, each standing for one message or for its conversation's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filed {
    /// Each message taken, by the copy it was. A change the worker has counts, as it does when it is the only one.
    pub taken: Vec<MessageCopy>,
    /// How many of their messages weren't: each is as it was.
    pub failed: usize,
    /// Of those taken, how many the worker has.
    pub queued: usize,
    pub undoable: bool,
    /// How many rows had none of their messages taken, or whose copy has gone; and whether any had only some.
    pub rows_failed: usize,
    pub partial: bool,
}

/// Rows accepted: each message with its acceptance, in order and once each; the messages each row stands for, none
/// where its copy has gone; and every message's name.
#[derive(Debug, Default)]
struct AcceptedRows {
    messages: Vec<(i64, Option<Accepted>)>,
    rows: Vec<Option<Vec<i64>>>,
    names: BTreeMap<i64, MessageCopy>,
}

impl AcceptedRows {
    /// How the rows went, by what each message came to: one that wasn't taken is as it was, and the rest stay changed.
    fn came_to(&self, results: &HashMap<i64, One>) -> Filed {
        let of = |pk: &i64| results.get(pk).copied().filter(|one| one.taken());
        let taken: Vec<(i64, One)> = self.messages.iter().filter_map(|(pk, _)| Some((*pk, of(pk)?))).collect();
        let (mut rows_failed, mut partial) = (0, false);
        for row in &self.rows {
            match row.as_ref().map(|pks| (pks.len(), pks.iter().filter(|pk| of(pk).is_some()).count())) {
                // A row that asks nothing of its messages is as it was asked to be.
                Some((0, _)) => {}
                Some((asked, went)) if went > 0 => partial |= went < asked,
                _ => rows_failed += 1,
            }
        }
        Filed {
            failed: self.messages.len() - taken.len(),
            queued: taken.iter().filter(|(_, one)| one.went == Went::Queued).count(),
            undoable: taken.iter().any(|(_, one)| one.undoable),
            taken: taken.iter().filter_map(|(pk, _)| self.names.get(pk).cloned()).collect(),
            rows_failed,
            partial,
        }
    }

    /// What the person is answered of a change of `kind` once it is accepted, and the tries to come after: NotFound
    /// where nothing of any row is there.
    fn answered(self, kind: &str) -> Result<(Filed, Accepting), Failure> {
        let filed = self.came_to(&self.messages.iter().map(|(pk, one)| (*pk, once_accepted(one.as_ref()))).collect());
        if filed.rows_failed == self.rows.len() {
            return Err(Problem::not_found(GONE).into());
        }
        Ok((filed, Accepting { kind: kind.to_owned(), accepted: self.messages }))
    }
}

/// What a change comes to once it is accepted, its try still to come (`Filing::try_accepted`): one asked before, under
/// the same request, is the worker's.
fn once_accepted(accepted: Option<&Accepted>) -> One {
    match accepted {
        None => One::never(Went::Gone),
        Some(accepted) if accepted.claimed.is_none() => One::never(Went::Queued),
        Some(accepted) => One { went: Went::Accepted, undoable: accepted.reversal.is_some() },
    }
}

/// A change its worker has.
fn queued(accepted: &Accepted) -> One {
    One { went: Went::Queued, undoable: accepted.reversal.is_some() }
}

/// A change whose try came to `tried`.
fn tried_to(accepted: &Accepted, tried: Outcome) -> One {
    match tried {
        Outcome::Applied => One { went: Went::Landed, undoable: accepted.reversal.is_some() },
        Outcome::Queued => queued(accepted),
        Outcome::Cancelled => One::never(Went::Cancelled),
        Outcome::Refused | Outcome::NoFolder | Outcome::Removed => One::never(Went::Refused),
    }
}

/// Changes a person was answered for once they were accepted, whose tries are still to come: `Filing::try_accepted`
/// runs them once that answer has gone.
#[derive(Debug)]
#[must_use = "a change accepted waits for its try, which try_accepted runs"]
pub struct Accepting {
    kind: String,
    accepted: Vec<(i64, Option<Accepted>)>,
}

impl Accepting {
    /// Whether no try is to come: nothing was accepted afresh.
    pub fn is_empty(&self) -> bool {
        !self.accepted.iter().any(|(_, one)| one.as_ref().is_some_and(|a| a.claimed.is_some()))
    }
}

#[derive(Debug)]
pub struct Filing {
    commands: Arc<MailCommands>,
    reads_back: Arc<ReadsBack>,
    folders: Arc<Folders>,
    gates: Arc<dyn Gates>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn Events>,
    stats: Arc<LiveStats>,
}

/// What wires Filing.
#[derive(Debug)]
pub struct FilingParts {
    pub commands: Arc<MailCommands>,
    /// What reads a discarded move's message again where it was.
    pub reads_back: Arc<ReadsBack>,
    pub folders: Arc<Folders>,
    pub gates: Arc<dyn Gates>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<dyn Events>,
    /// The counts the page shows, which a change that lands, or is given back, moves.
    pub stats: Arc<LiveStats>,
}

impl Filing {
    /// How long the tray's Discard waits for a try at the change to end.
    pub const PENDING_WAIT: Duration = Duration::from_secs(15);

    pub fn new(parts: FilingParts) -> Filing {
        let FilingParts { commands, reads_back, folders, gates, clock, events, stats } = parts;
        Filing { commands, reads_back, folders, gates, clock, events, stats }
    }

    /// The worker has changes to carry: it starts on them now, and the tray shows them. What another context queued
    /// on its own (a mute marking its thread read, a snooze waking read mail unread) says so here too.
    pub fn left_to_the_worker(&self) {
        self.commands.kick();
        self.stats.invalidate();
        self.events.publish(MailboxEvent::Page { topic: Topic::Outbox, data: json!({}) });
    }

    /// What the lists hold may have changed: the clients read theirs again, once however many messages it was of.
    fn lists_changed(&self) {
        self.events.publish(MailboxEvent::Page { topic: Topic::CommandsChanged, data: json!({}) });
    }

    /// A change landed on its server: the counts, and the rail's badges, move.
    fn invalidate(&self) {
        self.stats.invalidate();
        if let Err(fault) = self.folders.invalidate(None) {
            log::warning(TAG, "the rail's counts kept couldn't go", &[], Some(fault.class));
        }
    }

    /// The counts and the worker hear what tries came to, once however many came to the same.
    fn heard(&self, came_to: &CameTo) {
        let any = |of: fn(Outcome) -> bool| came_to.values().any(|tried| of(*tried));
        if any(|tried| tried == Outcome::Applied) {
            self.invalidate();
        }
        if any(|tried| tried == Outcome::Queued) {
            self.left_to_the_worker();
        }
        if any(Outcome::wont_happen) {
            // The message is listed again, or its marks are as they were.
            self.stats.invalidate();
        }
    }

    /// The tries at changes a person was answered for once they were accepted (`file_rows` and the rest), with no one
    /// waiting on them: the clients are told what became of them, moves that landed once for them all
    /// (`lists_changed`), a wait as the tray's (`left_to_the_worker`) and a refusal as the worker's
    /// (`MailboxEvent::Restored`, the tray's error). A mark that landed is told to no one: who asked for it shows it
    /// already. Run it once the answer has gone, on work of its own.
    pub fn try_accepted(&self, accepting: Accepting) {
        self.try_each(&accepting.kind, &accepting.accepted, Told::Later);
    }

    /// Flag changes another program asked for (`mm_server::mcp_marks`), left to the worker: what the lists show of
    /// them is read again now, as it is when each reaches its server.
    pub fn queue_flags(&self, changes: &[(i64, Vec<(&str, bool)>)]) -> Result<(), Fault> {
        self.commands.queue_flags(changes)?;
        self.invalidate();
        self.left_to_the_worker();
        self.lists_changed();
        Ok(())
    }

    /// Moves another program asked for (`mm_server::mcp_moves`), left to the worker, each a copy by its key and its
    /// folder, with its request's name: archived, or moved to the folder `to`. Whether each was accepted.
    pub fn queue_moves(
        &self,
        moves: &[(i64, &str, &str)],
        accounts: &BTreeSet<&str>,
        to: Option<&str>,
    ) -> Result<Vec<bool>, Fault> {
        let accepted = self.commands.queue_moves(if to.is_some() { "move" } else { "archive" }, moves, to)?;
        if let Some(to) = to {
            accounts.iter().try_for_each(|account| self.folders.touched(account, to))?;
        }
        self.invalidate();
        self.left_to_the_worker();
        self.lists_changed();
        Ok(accepted)
    }

    /// Set `flag` on the rows, or take it off, so that each reads as asked: the answer once every message's change is
    /// accepted, which its lists show from then on, and their tries, for `try_accepted`. A conversation's row reads as
    /// read when none of it is unread, and as starred when any of it is: so marking one read, or taking its star off,
    /// takes each message of it in its folder that stands in the way, and the other way round the row's own message
    /// alone, or where that has gone the latest the conversation has there.
    pub fn flag_rows(&self, flag: &str, on: bool, rows: &[RowName]) -> Result<(Filed, Accepting), Failure> {
        self.mark_rows(flag, on, rows, By::Request)
    }

    /// The rows were opened, so they read as read, as `flag_rows` marks them: by itself, as nobody asked for it.
    pub fn opened_rows(&self, rows: &[RowName]) -> Result<(Filed, Accepting), Failure> {
        self.mark_rows("seen", true, rows, By::Itself)
    }

    fn mark_rows(&self, flag: &str, on: bool, rows: &[RowName], by: By) -> Result<(Filed, Accepting), Failure> {
        let every = on == (flag == "seen");
        let asks = |tx: &dyn Tx, row: &RowName| {
            let Some(pks) = Self::stands_for(tx, row)? else { return Ok(None) };
            if row.conversation.is_none() {
                return Ok(Some(pks));
            }
            if !every {
                let own = Self::copy_named(tx, row)?.filter(|own| pks.contains(own)).or(pks.first().copied());
                return Ok(Some(own.into_iter().collect()));
            }
            let mut asked = Vec::new();
            for pk in pks {
                if tx.message(pk)?.is_some_and(|m| m.holds(flag) != on) {
                    asked.push(pk);
                }
            }
            Ok(Some(asked))
        };
        let accepted = command_ports::write(self.commands.store(), |tx| {
            Self::accept_rows(tx, rows, asks, |pk| self.commands.accept_flags_within(tx, pk, &[(flag, on)], by))
        })?;
        // Its lists show it from now on, and the counts with them.
        self.stats.invalidate();
        accepted.answered("flag")
    }

    /// The messages a conversation's row stands for: its thread in its folder. One without a thread id is a
    /// conversation of one, never the folder's unthreaded pool.
    fn conversation_of(tx: &dyn Tx, pk: i64) -> Result<Vec<i64>, Fault> {
        let Some(row) = tx.message(pk)? else { return Ok(Vec::new()) };
        if row.has_thread() {
            return tx.thread_pks_in(&row.account, &row.folder, row.thread_id.as_deref().unwrap_or_default());
        }
        Ok(vec![pk])
    }

    /// The message a row's own copy is, where that copy is still there.
    fn copy_named(tx: &dyn Tx, RowName { copy, .. }: &RowName) -> Result<Option<i64>, Fault> {
        tx.copy_pk(copy.key.0, &copy.folder, Some(copy.uid))
    }

    /// The messages a row stands for: its copy's, or where it stands for a conversation those the conversation has in
    /// the copy's folder, the latest first. The conversation is the one the copy is in now, since arriving mail may
    /// have joined it to another; where the copy has gone, the one the row names. None where nothing is there any more.
    fn stands_for(tx: &dyn Tx, row: &RowName) -> Result<Option<Vec<i64>>, Fault> {
        let pks = match (Self::copy_named(tx, row)?, &row.conversation) {
            (Some(pk), None) => vec![pk],
            (Some(pk), Some(_)) => Self::conversation_of(tx, pk)?,
            (None, Some(named)) if !named.thread_id.trim().is_empty() => {
                tx.thread_pks_in(&named.account, &row.copy.folder, &named.thread_id)?
            }
            (None, _) => Vec::new(),
        };
        Ok(Some(pks).filter(|pks| !pks.is_empty()))
    }

    /// Archive, trash or junk the rows as one, under one undo group: the answer once they are accepted, and their
    /// tries, for `try_accepted`. A row counts as failed if none of its messages could be, and as partial if only some
    /// were.
    pub fn file_rows(&self, verb: &str, rows: &[RowName], undo_group: &str) -> Result<(Filed, Accepting), Failure> {
        self.accept_moves(verb, rows, undo_group, None, None)?.answered(verb)
    }

    /// File the rows as `file_rows` does, but the caller waits for their tries (Tidy's run, a sender's cleanup), as
    /// long as they take about as long as one: what a server refused counts with what wasn't there, and nothing filed
    /// is an answer too. `request` names the moves, for who finds them by it again.
    pub fn file_rows_now(
        &self,
        verb: &str,
        rows: &[RowName],
        undo_group: &str,
        request: Option<&str>,
    ) -> Result<Filed, Fault> {
        let accepted = self.accept_moves(verb, rows, undo_group, request, None)?;
        Ok(accepted.came_to(&self.try_each(verb, &accepted.messages, Told::Now)))
    }

    /// Move the rows to a folder a person picked, as `file_rows` files them. A folder is one account's, so rows of two
    /// accounts are refused whole, before any leaves a list.
    pub fn move_rows(&self, to: &str, rows: &[RowName], undo_group: &str) -> Result<(Filed, Accepting), Failure> {
        let accounts: HashSet<String> = command_ports::read(self.commands.store(), |tx| {
            let mut accounts = HashSet::new();
            for row in rows {
                let one = match Self::copy_named(tx, row)? {
                    Some(pk) => Some(pk),
                    None => Self::stands_for(tx, row)?.and_then(|pks| pks.first().copied()),
                };
                if let Some(pk) = one {
                    accounts.extend(tx.message(pk)?.map(|m| m.account));
                }
            }
            Ok(accounts)
        })?;
        if accounts.is_empty() {
            return Err(Problem::not_found(GONE).into());
        }
        if accounts.len() > 1 {
            return Err(Problem::refused("those are in different accounts").into());
        }
        if to.is_empty() {
            return Err(Problem::bad_request().into());
        }
        if rows.iter().all(|row| row.copy.folder == to) {
            return Err(Problem::refused("it's in that folder already").into());
        }
        let account = accounts.into_iter().next().unwrap_or_default();
        self.folders.ensure_takes_filing(&account, to)?;
        let filed = self.accept_moves("move", rows, undo_group, None, Some(to))?.answered("move")?;
        self.folders.touched(&account, to)?;
        Ok(filed)
    }

    /// The rows' messages, each move accepted in one transaction, and what takes them back put on the undo stack in it,
    /// under one group.
    fn accept_moves(
        &self,
        verb: &str,
        rows: &[RowName],
        undo_group: &str,
        request: Option<&str>,
        to: Option<&str>,
    ) -> Result<AcceptedRows, Fault> {
        let accepted = command_ports::write(self.commands.store(), |tx| {
            let accepted = Self::accept_rows(tx, rows, Self::stands_for, |pk| {
                self.commands.accept_move_within(tx, verb, pk, request, to)
            })?;
            let back: Vec<Value> =
                accepted.messages.iter().filter_map(|(_, one)| one.as_ref()?.reversal.clone()).collect();
            undo::push(tx, &back, undo_group, self.clock.now())?;
            Ok(accepted)
        })?;
        // They have left the lists, and the counts with them.
        self.stats.invalidate();
        Ok(accepted)
    }

    /// Rows accepted in the caller's block: `asks` says which messages each row asks the change of, none where nothing
    /// of it is there any more, and all of them are read before `accept` takes the first off a list. Two rows of one
    /// conversation accept it once.
    fn accept_rows(
        tx: &dyn Tx,
        rows: &[RowName],
        asks: impl Fn(&dyn Tx, &RowName) -> Result<Option<Vec<i64>>, Fault>,
        accept: impl Fn(i64) -> Result<Option<Accepted>, Fault>,
    ) -> Result<AcceptedRows, Fault> {
        let rows = rows.iter().map(|row| asks(tx, row)).collect::<Result<Vec<_>, Fault>>()?;
        let all: Vec<i64> = rows.iter().flatten().flatten().copied().collect();
        let names = tx.names_of(&all)?;
        let mut seen = HashSet::new();
        let mut messages = Vec::new();
        for pk in all {
            if seen.insert(pk) {
                messages.push((pk, accept(pk)?));
            }
        }
        Ok(AcceptedRows { messages, rows, names })
    }

    /// Changes accepted and committed: a try at each, moves alike together (`command::runs`), on the gate with no
    /// transaction open. The tries take about as long as one: past FILE_WAIT the rest are left to the worker. Once one
    /// finds its verb has no folder to go to on its account (`Outcome::NoFolder`), the rest of that account's are
    /// forgone, since each would find the same: no server is asked again, and the one refusal is all that is told.
    fn try_each(&self, kind: &str, accepted: &[(i64, Option<Accepted>)], told: Told) -> HashMap<i64, One> {
        let mut out: HashMap<i64, One> = accepted.iter().map(|(pk, one)| (*pk, once_accepted(one.as_ref()))).collect();
        // Those to try, by their changes' numbers.
        let to_try = accepted.iter().filter_map(|(pk, one)| {
            let one = one.as_ref()?;
            Some((one.claimed.as_ref()?.id, (*pk, one)))
        });
        let to_try: BTreeMap<i64, (i64, &Accepted)> = to_try.collect();
        let mut runs = VecDeque::from(command::runs(to_try.values().filter_map(|(_, one)| one.claimed.as_ref())));
        // Tries after the answer: the first leaves the gate a moment to what its asker asks next, the next message's
        // body, and the rest follow it.
        let mut first = match told {
            Told::Now => Duration::ZERO,
            Told::Later => MailCommands::YIELD,
        };
        let wait = i64::try_from((first + MailCommands::FILE_WAIT).as_micros()).unwrap_or(i64::MAX);
        let until = Moment::from_micros(self.clock.now().micros().saturating_add(wait));
        let (mut tried, mut left) = (false, Vec::new());
        let mut nowhere: HashSet<&str> = HashSet::new();
        let mut forgone = false;
        while let Some(run) = runs.pop_front() {
            let ones: Vec<&Accepted> = run.iter().filter_map(|id| to_try.get(id).map(|(_, one)| *one)).collect();
            let Some(account) = ones.first().map(|one| one.account.as_str()) else { continue };
            let came_to = if nowhere.contains(account) {
                forgone = true;
                self.commands.forgo(&run).map(|()| run.iter().map(|id| (*id, Outcome::NoFolder)).collect())
            } else if tried && self.clock.now() >= until {
                left.extend(ones);
                out.extend(run.iter().filter_map(|id| to_try.get(id)).map(|(pk, one)| (*pk, queued(one))));
                continue;
            } else {
                tried = true;
                self.try_run(&ones, told, std::mem::take(&mut first))
            };
            let came_to = came_to.unwrap_or_else(|fault| {
                // They're back in the queue; the rest are claimed, and wait on this loop.
                log::warning(TAG, "%(what)s failed", &[(Field::What, kind)], Some(fault.class));
                run.iter().map(|id| (*id, Outcome::Queued)).collect()
            });
            match came_to.values().filter(|tried| **tried == Outcome::NoFolder).count() {
                0 => {}
                many => {
                    nowhere.insert(account);
                    forgone |= many > 1;
                }
            }
            self.heard(&came_to);
            for id in run.iter().rev() {
                match (came_to.get(id), to_try.get(id)) {
                    (Some(tried), Some((pk, one))) => drop(out.insert(*pk, tried_to(one, *tried))),
                    // It has to go alone.
                    _ => runs.push_front(vec![*id]),
                }
            }
        }
        if !left.is_empty() {
            if let Err(fault) = self.commands.leave_to_worker(&left) {
                log::warning(TAG, "%(what)s failed", &[(Field::What, kind)], Some(fault.class));
            }
            self.left_to_the_worker();
        }
        // Once for them all; the worker tells of each it was left. The rest of those with nowhere to go came back after
        // the first of them was told of.
        if forgone || kind != "flag" && out.values().any(|one| one.went == Went::Landed) {
            self.lists_changed();
        }
        out
    }

    /// A try at `run`, one change or moves alike: what each came to, but for one of many that has to go alone.
    fn try_run(&self, run: &[&Accepted], told: Told, first: Duration) -> Result<CameTo, Fault> {
        let claimed: Vec<&Command> = run.iter().filter_map(|one| one.claimed.as_ref()).collect();
        let ([one], [row]) = (run, &claimed[..]) else { return self.commands.submit_together(&claimed, told, first) };
        let tried = match told {
            Told::Now => self.commands.submit(one),
            Told::Later => self.commands.submit_after_answer(one, first),
        };
        Ok(CameTo::from([(row.id, tried?)]))
    }

    /// The tray's Retry: a change the queue gave up on goes back in.
    pub fn pending_retry(&self, id: i64) -> Result<(), Failure> {
        if !self.commands.retry(id)? {
            return Err(Problem::not_found("").into());
        }
        // Due now, which no wait for the next one due says.
        self.commands.kick();
        self.stats.invalidate();
        self.lists_changed();
        Ok(())
    }

    /// The tray's Discard, on the account's gate. A message whose row went when it was queued, or that the server put
    /// back where it was, is read back. A gate that stays held is Busy.
    pub fn pending_discard(&self, id: i64) -> Result<(), Failure> {
        let Some(row) = command_ports::read(self.commands.store(), |tx| tx.command(id))? else {
            return Err(Problem::not_found("").into());
        };
        let job = || -> Result<bool, Failure> {
            let Some(back) = self.commands.discard(id)? else { return Ok(false) };
            self.reads_back.taken_back([back]);
            Ok(true)
        };
        match on_gate(&*self.gates, &row.account, Priority::Interactive, Wait::For(Self::PENDING_WAIT), job) {
            Err(Refused::Busy) => return Err(Problem::new(Kind::Busy, "").into()),
            Err(Refused::Nested) => return Err(Fault::new("NestedGate").into()),
            Ok(Err(failure)) => return Err(failure),
            Ok(Ok(false)) => return Err(Problem::not_found("").into()),
            Ok(Ok(true)) => {}
        }
        self.stats.invalidate();
        self.lists_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDED: One = One { went: Went::Landed, undoable: true };
    const QUEUED: One = One { went: Went::Queued, undoable: true };

    fn copy(pk: i64) -> MessageCopy {
        MessageCopy::new(pk * 10, "INBOX", pk * 100)
    }

    /// Rows standing for these messages, none for a row whose copy has gone, each named for its pk.
    fn rows(each: &[Option<&[i64]>]) -> AcceptedRows {
        let rows: Vec<Option<Vec<i64>>> = each.iter().map(|row| row.map(<[i64]>::to_vec)).collect();
        let messages: Vec<(i64, Option<Accepted>)> = rows.iter().flatten().flatten().map(|pk| (*pk, None)).collect();
        let names = messages.iter().map(|(pk, _)| (*pk, copy(*pk))).collect();
        AcceptedRows { messages, rows, names }
    }

    #[test]
    fn rows_say_what_was_taken_of_them_and_what_wasnt() {
        let accepted = rows(&[Some(&[1]), Some(&[2, 3]), Some(&[4]), None]);
        let refused = One::never(Went::Refused);
        let filed = accepted.came_to(&HashMap::from([(1, LANDED), (2, QUEUED), (3, refused), (4, refused)]));
        assert_eq!(filed.taken, [copy(1), copy(2)]);
        assert_eq!((filed.failed, filed.queued, filed.undoable), (2, 1, true));
        assert_eq!((filed.rows_failed, filed.partial), (2, true), "one refused whole, one gone, and one taken in part");
    }

    #[test]
    fn a_change_asked_of_rows_of_which_nothing_is_there_is_not_found() {
        let gone = |rows: AcceptedRows| rows.answered("flag").map(|(filed, _)| filed);
        assert_eq!(gone(rows(&[None, None])), Err(Problem::not_found(GONE).into()));
        assert_eq!(gone(rows(&[Some(&[1])])), Err(Problem::not_found(GONE).into()), "on its way out already");
        assert_eq!(gone(rows(&[None, Some(&[])])).map(|filed| filed.rows_failed), Ok(1), "one asks nothing more of it");
    }
}
