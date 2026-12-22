//! Undo: a stack in the database, so it outlives a restart, of what reverses each thing a person did. It knows nothing
//! of what an entry means: each kind's reverser says, and runs on the account's gate, answering whether it went back.
//! An entry leaves the stack, committed, before any server is asked.
//!
//! An entry is kept for a day, and the stack holds the newest fifty, a group counting as one. The functions here
//! take their caller's block of work; `Undo`'s methods each take blocks of their own.

use std::fmt;
use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Kind, Problem, READ_ONLY};
use mm_kernel::events::Topic;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when;
use serde_json::{Value, json};

use crate::command_ports::{self, CommandStore, Tx};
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
    fault: Option<Fault>,
}

impl Stopped {
    /// `members` that didn't go back for `fault`: a read-only process's refusal is counted, and anything else logged.
    fn by(&mut self, fault: Fault, members: usize) {
        if fault == READ_ONLY {
            self.refused += members;
        } else {
            log::warning(TAG, "a group member: %(why)s", &[(Field::Why, fault.class)], None);
            self.fault = Some(fault);
        }
    }
}

/// What reverses entries of some kinds.
pub trait Reverser: Send + Sync + fmt::Debug {
    /// Whether it reverses an entry of `kind`.
    fn reverses(&self, kind: &str) -> bool;
    /// Reverse `entry`, on its account's gate: whether it went back. An error is a reversal that may go better another
    /// time.
    fn reverse(&self, entry: &Value) -> Result<bool, Fault>;
    /// Whether a group's entries of `kind` on one account go back together, at one turn of its gate
    /// (`reverse_together`), rather than one at a time: a sweep's hundreds ask the server once, not once each.
    fn together(&self, _kind: &str) -> bool {
        false
    }
    /// Reverse `entries`, all of one kind and one account, at one turn of its gate: whether each went back, in their
    /// order. An error is a reversal of them all that may go better another time.
    fn reverse_together(&self, entries: &[Value]) -> Result<Vec<bool>, Fault> {
        entries.iter().map(|entry| self.reverse(entry)).collect()
    }
}

fn oldest_kept(now: Moment) -> String {
    when::iso(Moment::from_micros(now.micros() - KEEP_FOR))
}

fn is_group(entry: &Value) -> bool {
    entry.get("kind").and_then(Value::as_str) == Some("bulk")
}

fn children(entry: &Value) -> Vec<Value> {
    entry.get("children").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn kind_of(entry: &Value) -> &str {
    entry.get("kind").and_then(Value::as_str).unwrap_or_default()
}

/// The gate an entry's reversal runs on: its account's, or none when it names none, as a snooze's doesn't, whose
/// reversal asks no server anything.
fn gate_of(entry: &Value) -> Option<&str> {
    entry.get("account").and_then(Value::as_str).filter(|a| !a.is_empty())
}

/// Put `entries` on the stack as `group`'s children, written once however many they are: with those of the top where it
/// gathers that group already, else on top in an entry of their own. Then keep only the newest `UNDO_MAX`, none older
/// than a day.
pub fn push(tx: &dyn Tx, entries: &[Value], group: &str, now: Moment) -> Result<(), Fault> {
    let Some(first) = entries.first() else { return Ok(()) };
    tx.undo_expire(&oldest_kept(now))?;
    match tx.undo_rows()?.into_iter().next().filter(|top| top.group.as_deref() == Some(group)) {
        Some(top) => {
            let mut held = top.entry;
            if let Some(Value::Array(children)) = held.get_mut("children") {
                children.extend_from_slice(entries);
            }
            tx.undo_update(top.id, &held)?;
        }
        None => {
            let label = first.get("label").cloned().unwrap_or_else(|| json!("Updated"));
            let held = json!({"kind": "bulk", "group": group, "label": label, "children": entries});
            tx.undo_insert(Some(group), &held, &when::iso(now))?;
        }
    }
    tx.undo_keep(UNDO_MAX)
}

/// Put an entry taken off the stack back on top: it, or what's left of its group, can be tried again.
pub fn put_back(tx: &dyn Tx, entry: &Value, now: Moment) -> Result<(), Fault> {
    let group = if is_group(entry) { entry.get("group").and_then(Value::as_str) } else { None };
    tx.undo_insert(group, entry, &when::iso(now))
}

/// Take the newest entry off the stack: None when none is left that may be undone.
pub fn pop(tx: &dyn Tx, now: Moment) -> Result<Option<Value>, Fault> {
    tx.undo_expire(&oldest_kept(now))?;
    let Some(top) = tx.undo_rows()?.into_iter().next() else { return Ok(None) };
    tx.undo_delete(top.id)?;
    Ok(Some(top.entry))
}

/// Take one group off the stack, wherever it stands; None when it has gone.
pub fn pop_group(tx: &dyn Tx, group: &str, now: Moment) -> Result<Option<Value>, Fault> {
    tx.undo_expire(&oldest_kept(now))?;
    let Some(held) = tx.undo_group_row(group)? else { return Ok(None) };
    tx.undo_delete(held.id)?;
    Ok(Some(held.entry))
}

/// There is nothing to reverse any more: the newest entry `names` is true of leaves the stack, or its group.
pub fn forget(tx: &dyn Tx, names: impl Fn(&Value) -> bool) -> Result<(), Fault> {
    for row in tx.undo_rows()? {
        if !is_group(&row.entry) {
            if names(&row.entry) {
                return tx.undo_delete(row.id);
            }
            continue;
        }
        let mut kids = children(&row.entry);
        let Some(hit) = kids.iter().rposition(&names) else { continue };
        kids.remove(hit);
        if kids.is_empty() {
            return tx.undo_delete(row.id);
        }
        let mut held = row.entry;
        held["children"] = Value::Array(kids);
        return tx.undo_update(row.id, &held);
    }
    Ok(())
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

    fn reverser(&self, kind: &str) -> Option<&Arc<dyn Reverser>> {
        self.reversers.iter().find(|r| r.reverses(kind))
    }

    /// `work` on `account`'s gate, as a person waits; with no account, at once, on no gate.
    fn on_gate<T>(&self, account: Option<&str>, work: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
        let Some(account) = account else { return work() };
        match on_gate(&*self.gates, account, Priority::Interactive, Wait::Ever, work) {
            Ok(done) => done,
            Err(Refused::Busy) => Err(Fault::new("Busy")),
            Err(Refused::Nested) => Err(Fault::new("NestedGate")),
        }
    }

    /// One entry's reversal, on its account's gate: whether it went back.
    fn reverse_one(&self, entry: &Value) -> Result<bool, Fault> {
        let Some(reverser) = self.reverser(kind_of(entry)) else { return Ok(false) };
        self.on_gate(gate_of(entry), || reverser.reverse(entry))
    }

    /// A group's members, newest first, each run of one kind and one account that goes back together (`together`) at
    /// one turn of its gate and the rest one at a time: whether each went back, in their order, and what stopped any.
    /// One run's or member's trouble never stops the rest.
    fn reverse_members(&self, newest_first: &[Value]) -> (Vec<bool>, Stopped) {
        let mut out = Vec::with_capacity(newest_first.len());
        let mut stopped = Stopped::default();
        let mut at = 0;
        while let Some(first) = newest_first.get(at) {
            let (kind, gate) = (kind_of(first), gate_of(first));
            let Some(reverser) = self.reverser(kind).filter(|r| r.together(kind)) else {
                out.push(self.reverse_one(first).unwrap_or_else(|fault| {
                    stopped.by(fault, 1);
                    false
                }));
                at += 1;
                continue;
            };
            let run = newest_first[at..].iter().take_while(|e| kind_of(e) == kind && gate_of(e) == gate).count();
            let members = &newest_first[at..at + run];
            match self.on_gate(gate, || reverser.reverse_together(members)) {
                Ok(went) => out.extend((0..run).map(|k| went.get(k).copied().unwrap_or(false))),
                Err(fault) => {
                    stopped.by(fault, run);
                    out.resize(at + run, false);
                }
            }
            at += run;
        }
        (out, stopped)
    }

    /// Take the last thing done off the stack and reverse it: what went back of it, and how much didn't. Nothing to
    /// undo is NotFound (`empty`), and none of it going back a Conflict. What didn't go back is on the stack again for
    /// another try, and so is all of it when a reversal failed and nothing went back, which goes on up: `READ_ONLY`
    /// where a read-only process would have to ask a server.
    pub fn undo_last(&self) -> Result<Undone, Failure> {
        let now = self.clock.now();
        let entry = self.on_stack(|tx| pop(tx, now))?;
        self.reverse(entry)
    }

    /// As undo_last, for one group wherever it stands on the stack.
    pub fn undo_group(&self, group: &str) -> Result<Undone, Failure> {
        let now = self.clock.now();
        let entry = self.on_stack(|tx| pop_group(tx, group, now))?;
        self.reverse(entry)
    }

    /// Reverse `entries`, the oldest first, which are no part of the stack: another program's moves, which the person
    /// takes back apart from their own. Whether each went back, in their order; one that didn't is left as it is.
    pub fn reverse_apart(&self, entries: &[Value]) -> Vec<bool> {
        let newest_first: Vec<Value> = entries.iter().rev().cloned().collect();
        let (mut went, _) = self.reverse_members(&newest_first);
        went.reverse();
        if went.contains(&true) {
            self.events.publish(MailboxEvent::Page { topic: Topic::UndoDone, data: json!({}) });
        }
        went
    }

    fn put_back(&self, entry: &Value) -> Result<(), Fault> {
        let now = self.clock.now();
        self.on_stack(|tx| put_back(tx, entry, now))
    }

    fn reverse(&self, entry: Option<Value>) -> Result<Undone, Failure> {
        let Some(entry) = entry else {
            return Err(Problem::new(Kind::NotFound, "").with("empty", Value::Bool(true)).into());
        };
        let mut kept = false;
        let done = self.reverse_entry(&entry, &mut kept);
        if let Err(Failure::Fault(fault)) = &done {
            if !kept {
                self.put_back(&entry)?;
            }
            // A read-only process's refusal asked no server: it stays to undo on a full run, and isn't an error.
            if *fault != READ_ONLY {
                log::error(TAG, "error", &[], Some(fault.class));
            }
        }
        done
    }

    fn reverse_entry(&self, entry: &Value, kept: &mut bool) -> Result<Undone, Failure> {
        let mut undone = if is_group(entry) {
            let mut kids = children(entry);
            // Newest first, as they were done.
            kids.reverse();
            let (went, stopped) = self.reverse_members(&kids);
            let mut left: Vec<Value> =
                kids.iter().zip(went).filter(|(_, went)| !went).map(|(child, _)| child.clone()).collect();
            let (reversed, failed) = (kids.len() - left.len(), left.len());
            if failed > 0 {
                left.reverse();
                let mut smaller = entry.clone();
                smaller["children"] = Value::Array(left);
                self.put_back(&smaller)?;
                *kept = true;
            }
            if reversed == 0 {
                // Nothing went back, and the answer says why: each would have asked a server, or one couldn't be asked.
                let why = if stopped.refused > 0 { Some(READ_ONLY) } else { stopped.fault };
                if let Some(fault) = why {
                    return Err(fault.into());
                }
            }
            Undone { reversed, failed, waiting_for_full_run: stopped.refused, label: None }
        } else {
            Undone { reversed: usize::from(self.reverse_one(entry)?), ..Undone::default() }
        };
        if undone.reversed == 0 {
            if !*kept {
                self.put_back(entry)?;
            }
            return Err(Problem::new(Kind::Conflict, COULDNT).into());
        }
        self.events.publish(MailboxEvent::Page { topic: Topic::UndoDone, data: json!({}) });
        undone.label = entry.get("label").and_then(Value::as_str).map(str::to_owned);
        Ok(undone)
    }
}
