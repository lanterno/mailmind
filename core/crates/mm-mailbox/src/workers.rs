//! What the Mailbox's background workers wait on: a `Kick` that wakes a worker now rather than at its next poll, a
//! `Stop` that ends every worker once its round in progress returns, and the worker a durable queue is drained by
//! (`run_forever`), the change queue's and the outbox's.
//!
//! A worker runs on a thread of its own, which the app starts (`mm_server::workers::Workers`); the served suites start
//! none and run each pass themselves (`work`). Waiting is all a worker does with time here: when a row comes due is the
//! clock's to say.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mm_kernel::errors::{Fault, caught};
use mm_kernel::log::{self, Field};

/// Wakes a worker that waits: a kick that comes while it is busy wakes its next wait at once, so none is missed.
#[derive(Debug, Default)]
pub struct Kick {
    kicked: Mutex<bool>,
    woken: Condvar,
}

impl Kick {
    /// Wake the worker now.
    pub fn kick(&self) {
        *held(&self.kicked) = true;
        self.woken.notify_all();
    }

    /// Wait until kicked, or for `timeout`; whether it was kicked. The kick is used up.
    pub fn wait(&self, timeout: Duration) -> bool {
        let kicked = held(&self.kicked);
        let (mut kicked, _) =
            self.woken.wait_timeout_while(kicked, timeout, |kicked| !*kicked).unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *kicked)
    }
}

/// Ends the workers: each stops once its round in progress returns, and one waiting wakes to stop.
#[derive(Debug, Default)]
pub struct Stop {
    stopped: AtomicBool,
    /// The kicks of the workers waiting, which a stop wakes.
    waiting: Mutex<Vec<Arc<Kick>>>,
}

impl Stop {
    /// A worker that waits on `kick` is woken by a stop.
    pub fn wakes(&self, kick: Arc<Kick>) {
        held(&self.waiting).push(kick);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        for kick in held(&self.waiting).iter() {
            kick.kick();
        }
    }

    pub fn is_set(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// Rows of a lane tried as one: a row alone, or several that go together.
pub type Run = Vec<i64>;

/// What is due, by the lane it goes in, an account's: each lane's oldest first.
pub type Lanes = BTreeMap<String, Vec<Run>>;

/// Rows due, oldest first, each named with its lane and tried alone.
pub fn lanes(due: Vec<(i64, String)>) -> Lanes {
    let mut lanes = Lanes::new();
    for (id, lane) in due {
        lanes.entry(lane).or_default().push(vec![id]);
    }
    lanes
}

/// A queue kept in the database that a worker drains: what it needs of one.
pub trait Queue: Send + Sync {
    /// What its log lines are tagged.
    fn tag(&self) -> &'static str;
    /// What wakes its worker now: something was queued.
    fn kicked(&self) -> Arc<Kick>;
    /// At boot: rows a crash left running go back to the queue.
    fn recover(&self) -> Result<(), Fault>;
    /// The clock's seconds now.
    fn now(&self) -> i64;
    /// Seconds from now until the next row comes due, at most a poll, and none when one has come due since the last
    /// look (`looked`).
    fn until_due(&self, looked: i64) -> i64;
    /// What is due now. A lane's rows go in turn, one lane beside another.
    fn due(&self) -> Result<Lanes, Fault>;
    /// A try at one of those runs, after which none of it is due any more but the rows it answers: those can't go
    /// together, and are to be tried next, each alone.
    fn take(&self, run: &[i64]) -> Result<Run, Fault>;
}

/// A lane's runs, in turn, until `stop`. One that fails, or panics, is logged, and the rest still go.
fn run_lane(queue: &dyn Queue, runs: Vec<Run>, stop: &Stop) {
    let mut runs = VecDeque::from(runs);
    while let Some(run) = runs.pop_front() {
        if stop.is_set() {
            return;
        }
        match caught(|| queue.take(&run)).and_then(|taken| taken) {
            Ok(alone) => alone.into_iter().rev().for_each(|id| runs.push_front(vec![id])),
            Err(fault) => {
                let first = run.first().copied().unwrap_or_default().to_string();
                log::error(queue.tag(), "#%(id)s errored", &[(Field::Id, &first)], Some(fault.class));
            }
        }
    }
}

/// One pass over what is due, each lane on a thread of its own: it returns once every lane has run.
pub fn drain(queue: &dyn Queue) -> Result<(), Fault> {
    let (due, stop) = (queue.due()?, Stop::default());
    std::thread::scope(|scope| {
        for runs in due.into_values() {
            scope.spawn(|| run_lane(queue, runs, &stop));
        }
    });
    Ok(())
}

/// The worker: put back what a crash left running, then a look at what is due as it starts, whenever kicked, when the
/// next row comes due (a retry's backoff ending), and at least every poll, until `stop`. What is due goes in its lane,
/// on a thread of its own that ends with it, and no look waits for one: so an account whose server never answers holds
/// up only its own rows. What a look finds for a lane still running goes once that has ended. A look that fails, or
/// panics, is logged, and the next comes as it would have. A stop waits for each lane's try in progress.
pub fn run_forever(queue: &dyn Queue, stop: &Stop) {
    let kicked = queue.kicked();
    stop.wakes(kicked.clone());
    if let Err(fault) = caught(|| queue.recover()).and_then(|recovered| recovered) {
        log::error(queue.tag(), "rows left running weren't put back", &[], Some(fault.class));
    }
    // The lanes running, and whether a look since found more for each.
    let running: Mutex<BTreeMap<String, bool>> = Mutex::default();
    std::thread::scope(|scope| {
        while !stop.is_set() {
            let looked = queue.now();
            let due = caught(|| queue.due()).and_then(|due| due).unwrap_or_else(|fault| {
                log::error(queue.tag(), "what is due wasn't read", &[], Some(fault.class));
                Lanes::default()
            });
            for (lane, runs) in due {
                if let Some(more) = held(&running).get_mut(&lane) {
                    *more = true;
                    continue;
                }
                held(&running).insert(lane.clone(), false);
                let (running, kicked) = (&running, &kicked);
                scope.spawn(move || {
                    run_lane(queue, runs, stop);
                    if held(running).remove(&lane) == Some(true) {
                        kicked.kick();
                    }
                });
            }
            kicked.wait(Duration::from_secs(u64::try_from(queue.until_due(looked)).unwrap_or_default()));
        }
    });
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}
