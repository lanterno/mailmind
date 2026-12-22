//! The IMAP gates: a gate for each account, so one account's slow server holds up only its own jobs.
//!
//! Jobs waiting for a gate go in priority order, then in the order they came. A job that passes several accounts
//! (`run_each`) waits until every one of their gates is free and takes them together, so two such jobs can't each
//! hold a gate the other waits for; while it waits, a job that would come after it for any of them waits too, so it
//! is never starved. A job that yields first (`run_yielding`, a change's try after its answer) waits in the place it
//! asked in from the start, but until its time is up it stands aside for a job a person waits on (`Interactive`),
//! which may take the gate meanwhile; any other job, the background's above all, waits behind it or is turned away.
//! A job runs on its caller's own thread, and a thread already holding a gate may not wait for one. A yield and a
//! wait count on the gates' time (`GateTime`): the system's monotonic clock, which a test may hold still.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mm_mailbox::gates::{Gates, Priority, Refused, Wait};

thread_local! {
    /// How many jobs this thread runs inside one another: a job may not wait inside a job.
    static HOLDING: Cell<usize> = const { Cell::new(0) };
    /// Which gates this thread's jobs hold, innermost last: what `holds` asks.
    static HELD_HERE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug, Default)]
struct State {
    /// The gates held now.
    held: HashMap<String, usize>,
    /// ((priority, arrival), gates) of each job waiting.
    waiting: Vec<((Priority, u64), Vec<String>)>,
    arrival: u64,
}

impl State {
    fn free(&self, gates: &[String]) -> bool {
        gates.iter().all(|gate| !self.held.contains_key(gate))
    }

    /// Whether a job waiting before `key` for any of the same gates must go first.
    fn ahead(&self, key: (Priority, u64), gates: &[String]) -> bool {
        self.waiting.iter().any(|(k, theirs)| *k < key && theirs.iter().any(|gate| gates.contains(gate)))
    }

    fn admissible(&self, key: (Priority, u64), gates: &[String]) -> bool {
        self.free(gates) && !self.ahead(key, gates)
    }

    /// Mark every one of `gates` held.
    fn hold(&mut self, gates: &[String]) {
        for gate in gates {
            *self.held.entry(gate.clone()).or_default() += 1;
        }
    }
}

/// The time the gates' yields and waits count on.
pub trait GateTime: Send + Sync + fmt::Debug {
    fn now(&self) -> Instant;
}

/// The system's monotonic clock: the gates' time but in a test that holds it still.
#[derive(Clone, Copy, Debug, Default)]
pub struct Monotonic;

impl GateTime for Monotonic {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// The gates of one process.
#[derive(Debug)]
pub struct AccountGates {
    state: Mutex<State>,
    changed: Condvar,
    time: Arc<dyn GateTime>,
}

impl Default for AccountGates {
    fn default() -> AccountGates {
        AccountGates::new()
    }
}

impl AccountGates {
    /// A gate for each account, on the system's monotonic clock.
    pub fn new() -> AccountGates {
        AccountGates::timed(Arc::new(Monotonic))
    }

    /// A gate for each account, its yields and waits counted on `time`. A gate waiting on a time that stands still
    /// looks at it again as often as the time it waits for would have taken on the system's clock.
    pub fn timed(time: Arc<dyn GateTime>) -> AccountGates {
        AccountGates { state: Mutex::default(), changed: Condvar::new(), time }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take every one of `gates` at once, waiting as `wait` says, once `first` has gone by: false when they didn't
    /// come free in time. It waits in the place it asked in from the start, so a job that asks after it waits behind
    /// it, and one that won't wait is turned away, as when a job holds the gates; but until `first` is up it takes
    /// nothing, and a job that comes before it, one a person waits on, may take the gates meanwhile. Its wait counts
    /// from the end of `first`.
    fn take(&self, gates: &[String], priority: Priority, wait: Wait, first: Duration) -> bool {
        let mut state = self.state();
        state.arrival += 1;
        let key = (priority, state.arrival);
        let asked = self.time.now();
        let yields = (!first.is_zero()).then(|| asked + first);
        if yields.is_none() && state.admissible(key, gates) {
            state.hold(gates);
            return true;
        }
        let from = yields.unwrap_or(asked);
        let ends = match wait {
            Wait::Not if yields.is_none() => return false,
            Wait::Not => Some(from),
            Wait::For(d) => Some(from + d),
            Wait::Ever => None,
        };
        // Waiting from the start, though yielding, keeps what asks after it behind it.
        let mut queued = false;
        if yields.is_some() {
            state.waiting.push((key, gates.to_vec()));
            queued = true;
        }
        let had = loop {
            let now = self.time.now();
            let yielding = yields.filter(|until| now < *until);
            if yielding.is_none() {
                if !queued {
                    state.waiting.push((key, gates.to_vec()));
                    queued = true;
                }
                if state.admissible(key, gates) {
                    break true;
                }
            }
            if ends.is_some_and(|ends| now >= ends) {
                break false;
            }
            state = match yielding.or(ends) {
                None => self.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner()),
                Some(until) => self
                    .changed
                    .wait_timeout(state, until.saturating_duration_since(now))
                    .map(|(state, _)| state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner().0),
            };
        };
        if queued {
            state.waiting.retain(|(k, _)| *k != key);
            // A job behind this one may go now.
            self.changed.notify_all();
        }
        if had {
            state.hold(gates);
        }
        had
    }

    fn give_back(&self, gates: &[String]) {
        let mut state = self.state();
        for gate in gates {
            if let Some(n) = state.held.get_mut(gate) {
                *n -= 1;
                if *n == 0 {
                    state.held.remove(gate);
                }
            }
        }
        self.changed.notify_all();
    }

    /// Run `job` with every one of `gates` held, taken together.
    fn run_on(
        &self,
        gates: Vec<String>,
        priority: Priority,
        wait: Wait,
        first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        if (wait != Wait::Not || !first.is_zero()) && HOLDING.with(Cell::get) > 0 {
            return Err(Refused::Nested);
        }
        if !self.take(&gates, priority, wait, first) {
            return Err(Refused::Busy);
        }
        HOLDING.with(|h| h.set(h.get() + 1));
        HELD_HERE.with(|held| held.borrow_mut().extend(gates.iter().cloned()));
        let _held = Held { gates: self, held: gates };
        job();
        Ok(())
    }
}

/// Gives a job's gates back when it ends, however it ends.
struct Held<'a> {
    gates: &'a AccountGates,
    held: Vec<String>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        HOLDING.with(|h| h.set(h.get().saturating_sub(1)));
        HELD_HERE.with(|here| {
            let mut here = here.borrow_mut();
            for gate in &self.held {
                if let Some(at) = here.iter().rposition(|g| g == gate) {
                    here.remove(at);
                }
            }
        });
        self.gates.give_back(&self.held);
    }
}

impl Gates for AccountGates {
    fn run(&self, account: &str, priority: Priority, wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        self.run_on(vec![account.to_owned()], priority, wait, Duration::ZERO, job)
    }

    fn run_yielding(
        &self,
        account: &str,
        priority: Priority,
        wait: Wait,
        first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.run_on(vec![account.to_owned()], priority, wait, first, job)
    }

    fn run_each(
        &self,
        accounts: &[&str],
        priority: Priority,
        wait: Wait,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        let mut gates: Vec<String> = accounts.iter().map(|a| (*a).to_owned()).collect();
        gates.sort_unstable();
        gates.dedup();
        self.run_on(gates, priority, wait, Duration::ZERO, job)
    }

    fn held(&self, account: &str) -> bool {
        self.state().held.contains_key(account)
    }

    fn holds(&self, account: &str) -> bool {
        HELD_HERE.with(|held| held.borrow().iter().any(|g| g == account))
    }
}
