//! Undo: a stack in the database, so it outlives a restart, of what reverses each thing a person did. It knows nothing
//! of what an entry means: each kind's reverser says, and runs on the account's gate, answering whether it went back.
//! An entry leaves the stack, committed, before any server is asked.
//!
//! An entry is kept for a day, and the stack holds the newest fifty, a group counting as one. The functions here
//! take their caller's block of work; `Undo`'s methods each take blocks of their own.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Kind, Problem, READ_ONLY, caught};
use mm_kernel::events::Topic;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when;
use serde_json::{Value, json};

use crate::command::reversed_by;
use crate::command_ports::{self, CommandStore, Tx, UndoRow};
use crate::gates::{Gates, Priority, Refused, Wait, on_gate};
use crate::sync_ports::{Events, MailboxEvent};

const TAG: &str = "undo";
/// How long an entry may be undone, in microseconds.
const KEEP_FOR: i64 = 24 * 3600 * 1_000_000;
/// How many entries the stack keeps; a group counts as one.
pub const UNDO_MAX: i64 = 50;

/// What an Undo took back. What didn't go back is on the stack again for another try.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Undone {
    /// What was done, in the words it was done in; None where its entry kept none.
    pub label: Option<String>,
    /// How many of its things went back, and how many didn't.
    pub reversed: usize,
    pub failed: usize,
    /// Of those that didn't, how many a read-only process kept for a full run, as each would ask a server: trying again
    /// here would only meet the same refusal.
    pub waiting_for_full_run: usize,
}

/// Why some of a group's members didn't go back: how many a read-only process refused, and what else stopped one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stopped {
    refused: usize,
    why: Option<NotReversed>,
}

impl Stopped {
    /// `members` that didn't go back for `why`: a read-only process's refusal is counted, and anything else logged.
    fn by(&mut self, why: NotReversed, members: usize) {
        if why == NotReversed::Fault(READ_ONLY) {
            self.refused += members;
        } else {
            log::warning(TAG, "a group member: %(why)s", &[(Field::Why, why.fault().class)], None);
            self.why = Some(why);
        }
    }
}

/// Why an entry wasn't reversed, this time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotReversed {
    /// Its account's server said nothing in all the time an answer is given, and would say as little to the next.
    Silence(Fault),
    /// Its account's server couldn't be reached, or let no one in.
    Unreached(Fault),
    Fault(Fault),
}

impl NotReversed {
    fn fault(self) -> Fault {
        let (NotReversed::Silence(fault) | NotReversed::Unreached(fault) | NotReversed::Fault(fault)) = self;
        fault
    }
}

impl From<Fault> for NotReversed {
    fn from(fault: Fault) -> NotReversed {
        NotReversed::Fault(fault)
    }
}

/// What reverses entries of some kinds.
pub trait Reverser: Send + Sync + fmt::Debug {
    /// Whether it reverses an entry of `kind`.
    fn reverses(&self, kind: &str) -> bool;
    /// Reverse `entry`, on its account's gate: whether it went back. An error is a reversal that may go better another
    /// time.
    fn reverse(&self, entry: &Value) -> Result<bool, NotReversed>;
    /// Whether a group's entries of `kind` on one account go back together, at one turn of its gate
    /// (`reverse_together`), rather than one at a time: a sweep's hundreds ask the server once, not once each.
    fn together(&self, _kind: &str) -> bool {
        false
    }
    /// Reverse `entries`, all of one kind and one account, at one turn of its gate: whether each went back, in their
    /// order. An error is a reversal of them all that may go better another time.
    fn reverse_together(&self, entries: &[Value]) -> Result<Vec<bool>, NotReversed> {
        entries.iter().map(|entry| self.reverse(entry)).collect()
    }
}

fn oldest_kept(now: Moment) -> String {
    when::iso(Moment::from_micros(now.micros() - KEEP_FOR))
}

/// What an entry reverses, oldest first: a group's children, or an entry alone itself.
fn members(entry: &Value) -> Vec<Value> {
    match entry.get("children") {
        Some(Value::Array(children)) => children.clone(),
        _ => vec![entry.clone()],
    }
}

/// `entry` with only `left` to reverse.
fn with_only(entry: &Value, left: Vec<Value>) -> Value {
    let mut entry = entry.clone();
    if let Some(children) = entry.get_mut("children") {
        *children = Value::Array(left);
    }
    entry
}

fn kind_of(entry: &Value) -> &str {
    entry.get("kind").and_then(Value::as_str).unwrap_or_default()
}

/// The gate an entry's reversal runs on: its account's, or none when it names none, as a snooze's doesn't, whose
/// reversal asks no server anything.
fn gate_of(entry: &Value) -> Option<&str> {
    entry.get("account").and_then(Value::as_str).filter(|a| !a.is_empty())
}

/// Put `entries` on the stack as `group`'s children, written once however many they are: with those it gathers already,
/// wherever it stands, else on top in an entry of its own. Then keep only the newest `UNDO_MAX`, none older than a day.
pub fn push(tx: &dyn Tx, entries: &[Value], group: &str, now: Moment) -> Result<(), Fault> {
    let Some(first) = entries.first() else { return Ok(()) };
    tx.undo_expire(&oldest_kept(now))?;
    match tx.undo_group_row(group)? {
        Some(row) => {
            let gathered = [members(&row.entry).as_slice(), entries].concat();
            tx.undo_update(row.id, &with_only(&row.entry, gathered))?;
        }
        None => {
            let label = first.get("label").cloned().unwrap_or_else(|| json!("Updated"));
            let held = json!({"kind": "bulk", "group": group, "label": label, "children": entries});
            tx.undo_insert(group, &held, &when::iso(now))?;
        }
    }
    tx.undo_keep(UNDO_MAX)
}

/// Take the newest entry off the stack, or the newest of `group`, wherever it stands: None when none is left that may
/// be undone.
fn take(tx: &dyn Tx, group: Option<&str>, now: Moment) -> Result<Option<UndoRow>, Fault> {
    tx.undo_expire(&oldest_kept(now))?;
    let row = match group {
        Some(group) => tx.undo_group_row(group)?,
        None => tx.undo_top()?,
    };
    if let Some(row) = &row {
        tx.undo_delete(row.id)?;
    }
    Ok(row)
}

/// Put what is `left` of an entry taken off back where it stood, for another try, as old as it was: with what its group
/// has gathered since, where it has.
fn give_back(tx: &dyn Tx, taken: &UndoRow, left: Vec<Value>) -> Result<(), Fault> {
    let since = taken.group.as_deref().map_or(Ok(None), |group| tx.undo_group_row(group))?;
    match since {
        Some(row) => {
            let gathered = [left, members(&row.entry)].concat();
            tx.undo_update(row.id, &with_only(&row.entry, gathered))
        }
        None => tx.undo_restore(&UndoRow { entry: with_only(&taken.entry, left), ..taken.clone() }),
    }
}

/// The command `id` won't happen, or was dropped, so there is nothing to reverse: its entry leaves the stack. The group
/// that has nothing left with it, whose Undo a client may still offer.
pub fn forget(tx: &dyn Tx, id: i64) -> Result<Option<String>, Fault> {
    for row in tx.undo_rows()? {
        let mut left = members(&row.entry);
        let Some(at) = left.iter().position(|entry| reversed_by(entry) == Some(id)) else { continue };
        left.remove(at);
        if left.is_empty() {
            tx.undo_delete(row.id)?;
            return Ok(row.group);
        }
        tx.undo_update(row.id, &with_only(&row.entry, left))?;
        return Ok(None);
    }
    Ok(None)
}

/// Tell the clients that this group, if any, has nothing left to take back, so that none offers its Undo any more.
pub fn tell_gone(events: &dyn Events, group: Option<String>) {
    if let Some(group) = group {
        events.publish(MailboxEvent::Page { topic: Topic::UndoGone, data: json!({"group": group}) });
    }
}

/// The use case: Undo's button, and its count.
#[derive(Debug)]
pub struct Undo {
    store: Arc<dyn CommandStore>,
    gates: Arc<dyn Gates>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn Events>,
    reversers: Vec<Arc<dyn Reverser>>,
    /// One change to the stack at a time.
    lock: Mutex<()>,
}

const COULDNT: &str = "couldn\u{2019}t undo \u{2014} the message may have moved";
/// What an Undo says when nothing went back because its server said nothing, or couldn't be reached.
const SILENT: &str = "Couldn\u{2019}t undo: the mail server didn\u{2019}t answer in time. Try again in a moment.";
const UNREACHED: &str = "Couldn\u{2019}t undo: the mail server couldn\u{2019}t be reached. Try again in a moment.";

impl Undo {
    pub fn new(
        store: Arc<dyn CommandStore>,
        gates: Arc<dyn Gates>,
        clock: Arc<dyn Clock>,
        events: Arc<dyn Events>,
        reversers: Vec<Arc<dyn Reverser>>,
    ) -> Undo {
        Undo { store, gates, clock, events, reversers, lock: Mutex::new(()) }
    }

    fn on_stack<T>(&self, work: impl FnOnce(&dyn Tx) -> Result<T, Fault>) -> Result<T, Fault> {
        let _one = self.lock.lock().map_err(|_| Fault::new("PoisonedLock"))?;
        command_ports::write(&*self.store, work)
    }

    /// The undo stack, oldest first.
    pub fn entries(&self) -> Result<Vec<Value>, Fault> {
        let oldest = oldest_kept(self.clock.now());
        command_ports::read(&*self.store, |tx| tx.undo_entries(&oldest))
    }

    /// `work` on `account`'s gate, as a person waits; with no account, at once, on no gate.
    fn on_gate<T>(
        &self,
        account: Option<&str>,
        work: impl FnOnce() -> Result<T, NotReversed>,
    ) -> Result<T, NotReversed> {
        let Some(account) = account else { return work() };
        match on_gate(&*self.gates, account, Priority::Interactive, Wait::Ever, work) {
            Ok(done) => done,
            Err(Refused::Busy) => Err(Fault::new("Busy").into()),
            Err(Refused::Nested) => Err(Fault::new("NestedGate").into()),
        }
    }

    /// Members, newest first, each run of one kind and one account that goes back together (`together`) at one turn of
    /// its gate and the rest one at a time: whether each went back, in their order, and what stopped any. One run's or
    /// member's trouble, a panic among them, never stops the rest, but for its account's server saying nothing: that is
    /// waited out once, and no other member of the account's is tried.
    fn reverse_members(&self, newest_first: &[Value]) -> (Vec<bool>, Stopped) {
        let mut out = Vec::with_capacity(newest_first.len());
        let mut stopped = Stopped::default();
        let mut silent: HashMap<&str, NotReversed> = HashMap::new();
        let mut at = 0;
        while let Some(first) = newest_first.get(at) {
            let (kind, gate) = (kind_of(first), gate_of(first));
            if let Some(why) = gate.and_then(|account| silent.get(account)) {
                stopped.by(*why, 1);
                out.push(false);
                at += 1;
                continue;
            }
            let reverser = self.reversers.iter().find(|r| r.reverses(kind));
            let together = reverser.is_some_and(|r| r.together(kind));
            let alike = |e: &&Value| kind_of(e) == kind && gate_of(e) == gate;
            let run = if together { newest_first[at..].iter().take_while(alike).count() } else { 1 };
            let reversal = || match reverser {
                Some(reverser) if together => reverser.reverse_together(&newest_first[at..at + run]),
                Some(reverser) => Ok(vec![reverser.reverse(first)?]),
                None => Ok(Vec::new()),
            };
            match caught(|| self.on_gate(gate, reversal)).unwrap_or_else(|panic| Err(panic.into())) {
                Ok(went) => out.extend((0..run).map(|k| went.get(k).copied().unwrap_or(false))),
                Err(why) => {
                    if let (NotReversed::Silence(_), Some(account)) = (why, gate) {
                        silent.insert(account, why);
                    }
                    stopped.by(why, run);
                    out.resize(at + run, false);
                }
            }
            at += run;
        }
        (out, stopped)
    }

    /// Take the last thing done off the stack and reverse it: what went back of it, and how much didn't. Nothing to
    /// undo is NotFound (`empty`), and none of it going back a Conflict; Unreachable, in words, where its server is why;
    /// or the fault that stopped it: `READ_ONLY` where a read-only process would have to ask a server. What didn't go
    /// back is on the stack again, where it stood, for another try.
    pub fn undo_last(&self) -> Result<Undone, Failure> {
        self.undo(None)
    }

    /// As undo_last, for one group wherever it stands on the stack.
    pub fn undo_group(&self, group: &str) -> Result<Undone, Failure> {
        self.undo(Some(group))
    }

    /// Reverse `entries`, the oldest first, which are no part of the stack: another program's moves, which the person
    /// takes back apart from their own. Whether each went back, in their order; one that didn't is left as it is.
    pub fn reverse_apart(&self, entries: &[Value]) -> Vec<bool> {
        let newest_first: Vec<Value> = entries.iter().rev().cloned().collect();
        let (mut went, _) = self.reverse_members(&newest_first);
        went.reverse();
        if went.contains(&true) {
            self.tell_done();
        }
        went
    }

    /// Something went back: the lists hear it, and so does what counts the changes on their way (`CommandsChanged`), as
    /// one that hadn't landed yet is on its way no more.
    fn tell_done(&self) {
        for topic in [Topic::UndoDone, Topic::CommandsChanged] {
            self.events.publish(MailboxEvent::Page { topic, data: json!({}) });
        }
    }

    fn undo(&self, group: Option<&str>) -> Result<Undone, Failure> {
        let now = self.clock.now();
        let Some(taken) = self.on_stack(|tx| take(tx, group, now))? else {
            return Err(Problem::new(Kind::NotFound, "").with("empty", Value::Bool(true)).into());
        };
        // Newest first, as they were done.
        let mut asked = members(&taken.entry);
        asked.reverse();
        let (went, stopped) = self.reverse_members(&asked);
        let reversed = went.iter().filter(|went| **went).count();
        let mut left: Vec<Value> = asked.into_iter().zip(&went).filter(|(_, went)| !**went).map(|(e, _)| e).collect();
        let failed = left.len();
        if failed > 0 {
            left.reverse();
            self.on_stack(|tx| give_back(tx, &taken, left))?;
        }
        if reversed == 0 {
            return Err(match stopped {
                // It asked no server: it stays to undo on a full run, and isn't an error.
                Stopped { refused: 1.., .. } => READ_ONLY.into(),
                Stopped { why: Some(why), .. } => {
                    log::error(TAG, "error", &[], Some(why.fault().class));
                    match why {
                        NotReversed::Silence(_) => Problem::new(Kind::Unreachable, SILENT).into(),
                        NotReversed::Unreached(_) => Problem::new(Kind::Unreachable, UNREACHED).into(),
                        NotReversed::Fault(fault) => fault.into(),
                    }
                }
                _ => Problem::new(Kind::Conflict, COULDNT).into(),
            });
        }
        self.tell_done();
        if failed == 0 {
            tell_gone(&*self.events, taken.group.clone());
        }
        let label = taken.entry.get("label").and_then(Value::as_str).map(str::to_owned);
        Ok(Undone { label, reversed, failed, waiting_for_full_run: stopped.refused })
    }
}
