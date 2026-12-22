//! The gate each account's live-IMAP work passes, as the use cases ask for it: a job runs with its account's gate held,
//! so no two jobs talk to one account's server at once, and one account's slow server holds up no other's jobs. The
//! program keeps a gate for each account and implements `Gates`.
//!
//! A job runs on its caller's own thread. A job never waits on a gate itself: one that would is refused, rather than
//! wait forever on its own thread.

use std::fmt;
use std::time::Duration;

/// Which job runs first when several wait for one gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// The user waits on it: open a body, file a message, undo, list folders.
    Interactive = 0,
    /// Set going by the user, done after: queued changes, a send's Sent copy.
    AfterUser = 1,
    /// Bringing a folder up to date.
    Sync = 2,
    /// Reconcile, body backfill, prefetch, expiry.
    Maintenance = 3,
}

/// How long a job waits for its gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Not at all: a held gate is `Busy` at once.
    Not,
    /// At most this long.
    For(Duration),
    /// Until the gate comes free.
    Ever,
}

/// Why a job didn't run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Its gate didn't come free in time.
    Busy,
    /// It would have waited on a gate from inside a job.
    Nested,
}

/// The gates, as the program keeps them.
pub trait Gates: Send + Sync + fmt::Debug {
    /// Run `job` with `account`'s gate held; the gate comes free when it returns.
    fn run(&self, account: &str, priority: Priority, wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused>;

    /// Run `job` with the gate of each of `accounts` held: a job that works on two accounts' servers, as a draft
    /// moved from one account to another does. It waits until every one of them is free and takes them together,
    /// so two such jobs never each hold one the other waits for. The default takes them one inside another, in
    /// their sorted order, which only gates that never refuse a job waiting inside a job may use.
    fn run_each(
        &self,
        accounts: &[&str],
        priority: Priority,
        wait: Wait,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        let mut sorted = accounts.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        match sorted.split_first() {
            None => {
                job();
                Ok(())
            }
            Some((first, [])) => self.run(first, priority, wait, job),
            Some((first, rest)) => {
                let mut inner = Ok(());
                self.run(first, priority, wait, &mut || inner = self.run_each(rest, priority, wait, job))?;
                inner
            }
        }
    }

    /// Run `job` as `run` does, but only once `first` has gone by, in which the gate is left to a job a person waits
    /// on (`Priority::Interactive`): a try a person was answered for before it ran (`MailCommands::submit_after_answer`),
    /// which lets what they ask next, the next message's body, go before its exchange with the server. It keeps its
    /// place from the start, so any other job that asks meanwhile, the background's, waits behind it or is turned away.
    /// `wait` counts from the end of `first`. The default stands aside for nothing, as gates that keep no order may.
    fn run_yielding(
        &self,
        account: &str,
        priority: Priority,
        wait: Wait,
        _first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.run(account, priority, wait, job)
    }

    /// Whether `account`'s gate is held now, by any job.
    fn held(&self, account: &str) -> bool;

    /// Whether the job running on this thread holds `account`'s gate. No other job talks to that account's server
    /// meanwhile, so it may be lent the connection kept for it (`kept`). Gates that keep no such record say no.
    fn holds(&self, _account: &str) -> bool {
        false
    }
}

/// Run `job` with `account`'s gate held, and what it answered.
pub fn on_gate<T>(
    gates: &dyn Gates,
    account: &str,
    priority: Priority,
    wait: Wait,
    job: impl FnOnce() -> T,
) -> Result<T, Refused> {
    let mut job = Some(job);
    let mut answer = None;
    gates.run(account, priority, wait, &mut || {
        if let Some(job) = job.take() {
            answer = Some(job());
        }
    })?;
    answer.ok_or(Refused::Busy)
}

/// Run `job` with `account`'s gate held, once `first` has gone by (`Gates::run_yielding`), and what it answered.
pub fn on_gate_yielding<T>(
    gates: &dyn Gates,
    account: &str,
    priority: Priority,
    wait: Wait,
    first: Duration,
    job: impl FnOnce() -> T,
) -> Result<T, Refused> {
    let mut job = Some(job);
    let mut answer = None;
    gates.run_yielding(account, priority, wait, first, &mut || {
        if let Some(job) = job.take() {
            answer = Some(job());
        }
    })?;
    answer.ok_or(Refused::Busy)
}

/// Run `job` with the gate of each of `accounts` held (`Gates::run_each`), and what it answered.
pub fn on_gates<T>(
    gates: &dyn Gates,
    accounts: &[&str],
    priority: Priority,
    wait: Wait,
    job: impl FnOnce() -> T,
) -> Result<T, Refused> {
    let mut job = Some(job);
    let mut answer = None;
    gates.run_each(accounts, priority, wait, &mut || {
        if let Some(job) = job.take() {
            answer = Some(job());
        }
    })?;
    answer.ok_or(Refused::Busy)
}
