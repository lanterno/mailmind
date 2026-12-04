//! The IMAP gates: a gate for each account, so one account's slow server holds up only its own jobs.
//!
//! Jobs waiting for a gate go in priority order, then in the order they came. A job that passes several accounts
//! (`run_each`) waits until every one of their gates is free and takes them together, so two such jobs can't each
//! hold a gate the other waits for; while it waits, a job that would come after it for any of them waits too, so it
//! is never starved. A job runs on its caller's own thread, and a thread already holding a gate may not wait for one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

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
}

/// The gates of one process.
#[derive(Debug, Default)]
pub struct AccountGates {
    state: Mutex<State>,
    changed: Condvar,
}

impl AccountGates {
    /// A gate for each account.
    pub fn new() -> AccountGates {
        AccountGates::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take every one of `gates` at once, waiting as `wait` says: false when they didn't come free in time.
    fn take(&self, gates: &[String], priority: Priority, wait: Wait) -> bool {
        let mut state = self.state();
        state.arrival += 1;
        let key = (priority, state.arrival);
        if !state.admissible(key, gates) {
            let ends = match wait {
                Wait::Not => return false,
                Wait::For(d) => Some(Instant::now() + d),
                Wait::Ever => None,
            };
            state.waiting.push((key, gates.to_vec()));
            let mut had = true;
            while !state.admissible(key, gates) {
                match ends {
                    None => state = self.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner()),
                    Some(ends) => {
                        let left = ends.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            had = false;
                            break;
                        }
                        state = self
                            .changed
                            .wait_timeout(state, left)
                            .map(|(state, _)| state)
                            .unwrap_or_else(|poisoned| poisoned.into_inner().0);
                    }
                }
            }
            state.waiting.retain(|(k, _)| *k != key);
            // A job behind this one may go now.
            self.changed.notify_all();
            if !had {
                return false;
            }
        }
        for gate in gates {
            *state.held.entry(gate.clone()).or_default() += 1;
        }
        true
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
    fn run_on(&self, gates: Vec<String>, priority: Priority, wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        if wait != Wait::Not && HOLDING.with(Cell::get) > 0 {
            return Err(Refused::Nested);
        }
        if !self.take(&gates, priority, wait) {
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
        self.run_on(vec![account.to_owned()], priority, wait, job)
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
        self.run_on(gates, priority, wait, job)
    }

    fn held(&self, account: &str) -> bool {
        self.state().held.contains_key(account)
    }

    fn holds(&self, account: &str) -> bool {
        HELD_HERE.with(|held| held.borrow().iter().any(|g| g == account))
    }
}
