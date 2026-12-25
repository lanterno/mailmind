//! What the background workers wait on: a kick that wakes one now, a stop that ends them, and the worker that drains a
//! durable queue.

#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_kernel::errors::Fault;
use mm_mailbox::workers::{Kick, Lanes, Queue, Run, Stop, drain, lanes, run_forever};

/// Long enough that a test which waits it out has gone wrong.
const LONG: Duration = Duration::from_secs(30);

fn until(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !what() {
        assert!(Instant::now() < deadline, "it never came");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_kick_wakes_a_wait_and_is_used_up() {
    let kick = Kick::default();
    // One that comes before the wait isn't missed.
    kick.kick();
    let began = Instant::now();
    assert!(kick.wait(LONG));
    assert!(began.elapsed() < LONG);
    // And it is used up: the next wait waits it out.
    assert!(!kick.wait(Duration::from_millis(20)));
}

#[test]
fn a_kick_from_another_thread_wakes_one_waiting() {
    let kick = Arc::new(Kick::default());
    let waiting = {
        let kick = kick.clone();
        std::thread::spawn(move || kick.wait(LONG))
    };
    std::thread::sleep(Duration::from_millis(20));
    kick.kick();
    assert!(waiting.join().unwrap());
}

#[derive(Debug, Default)]
struct Counted {
    kicked: Arc<Kick>,
    recovered: AtomicUsize,
    /// How many times it was asked what is due.
    looked: AtomicUsize,
    /// The next look fails, once.
    failing: AtomicUsize,
    /// The next look panics, once.
    panicking: AtomicUsize,
}

impl Queue for Counted {
    fn tag(&self) -> &'static str {
        "test"
    }

    fn kicked(&self) -> Arc<Kick> {
        self.kicked.clone()
    }

    fn recover(&self) -> Result<(), Fault> {
        self.recovered.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn now(&self) -> i64 {
        1_793_620_800
    }

    fn until_due(&self, _looked: i64) -> i64 {
        30
    }

    fn due(&self) -> Result<Lanes, Fault> {
        self.looked.fetch_add(1, Ordering::SeqCst);
        assert!(self.panicking.swap(0, Ordering::SeqCst) == 0, "a look that panics");
        if self.failing.swap(0, Ordering::SeqCst) > 0 { Err(Fault::new("Failed")) } else { Ok(Lanes::new()) }
    }

    fn take(&self, _run: &[i64]) -> Result<Run, Fault> {
        unreachable!("nothing is due")
    }
}

#[test]
fn the_worker_puts_back_what_a_crash_left_then_looks_as_it_starts_and_each_time_it_is_kicked_until_stopped() {
    let queue = Arc::new(Counted::default());
    let stop = Arc::new(Stop::default());
    let worker = {
        let (queue, stop) = (queue.clone(), stop.clone());
        std::thread::spawn(move || run_forever(&*queue, &stop))
    };
    until(|| queue.looked.load(Ordering::SeqCst) == 1);
    assert_eq!(queue.recovered.load(Ordering::SeqCst), 1);
    // Nothing is due for 30 seconds: only a kick brings another look.
    queue.failing.store(1, Ordering::SeqCst);
    queue.kicked.kick();
    until(|| queue.looked.load(Ordering::SeqCst) == 2);
    // A look that failed is logged, and the next kick still brings one.
    queue.kicked.kick();
    until(|| queue.looked.load(Ordering::SeqCst) == 3);
    // A stop wakes it from its wait, and it ends with no look more.
    let began = Instant::now();
    stop.stop();
    worker.join().unwrap();
    assert!(began.elapsed() < LONG);
    assert_eq!(queue.looked.load(Ordering::SeqCst), 3);
    assert_eq!(queue.recovered.load(Ordering::SeqCst), 1);
}

#[test]
fn a_look_that_panics_is_logged_and_the_worker_goes_on() {
    let queue = Arc::new(Counted::default());
    let stop = Arc::new(Stop::default());
    let worker = {
        let (queue, stop) = (queue.clone(), stop.clone());
        std::thread::spawn(move || run_forever(&*queue, &stop))
    };
    until(|| queue.looked.load(Ordering::SeqCst) == 1);
    queue.panicking.store(1, Ordering::SeqCst);
    queue.kicked.kick();
    until(|| queue.looked.load(Ordering::SeqCst) == 2);
    // The worker's thread is still there, and the next kick still brings a look.
    queue.kicked.kick();
    until(|| queue.looked.load(Ordering::SeqCst) == 3);
    assert!(!worker.is_finished());
    stop.stop();
    worker.join().unwrap();
}

#[test]
fn a_worker_started_after_the_stop_ends_at_once() {
    let queue = Counted::default();
    let stop = Stop::default();
    stop.stop();
    assert!(stop.is_set());
    run_forever(&queue, &stop);
    assert_eq!(queue.looked.load(Ordering::SeqCst), 0);
}

/// Rows due until they are taken, each in its lane, "ada" held as long as a test holds it.
#[derive(Debug, Default)]
struct Rows {
    kicked: Arc<Kick>,
    due: Mutex<Vec<(i64, String)>>,
    /// The rows being taken, and those taken.
    taking: Mutex<Vec<i64>>,
    taken: Mutex<Vec<i64>>,
    held: AtomicBool,
}

impl Rows {
    fn queue(&self, id: i64, lane: &str) {
        self.due.lock().unwrap().push((id, lane.to_owned()));
        self.kicked.kick();
    }

    fn taken(&self) -> Vec<i64> {
        self.taken.lock().unwrap().clone()
    }
}

impl Queue for Rows {
    fn tag(&self) -> &'static str {
        "test"
    }

    fn kicked(&self) -> Arc<Kick> {
        self.kicked.clone()
    }

    fn recover(&self) -> Result<(), Fault> {
        Ok(())
    }

    fn now(&self) -> i64 {
        1_793_620_800
    }

    fn until_due(&self, _looked: i64) -> i64 {
        3600
    }

    fn due(&self) -> Result<Lanes, Fault> {
        Ok(lanes(self.due.lock().unwrap().clone()))
    }

    fn take(&self, run: &[i64]) -> Result<Run, Fault> {
        let [id] = *run else { panic!("each goes alone here") };
        self.taking.lock().unwrap().push(id);
        let lane = self.due.lock().unwrap().iter().find(|(due, _)| *due == id).unwrap().1.clone();
        until(|| lane != "ada" || !self.held.load(Ordering::SeqCst));
        self.due.lock().unwrap().retain(|(due, _)| *due != id);
        self.taken.lock().unwrap().push(id);
        match id {
            90 => panic!("a row that panics"),
            91 => Err(Fault::new("Failed")),
            _ => Ok(Run::new()),
        }
    }
}

/// What a quit left queued, or a send whose Undo window ended while nothing ran: no kick is coming for it.
#[test]
fn a_row_due_when_the_worker_starts_is_taken_at_once_not_at_its_first_poll() {
    let (rows, stop) = (Rows::default(), Stop::default());
    rows.due.lock().unwrap().push((1, "ada".to_owned()));
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&rows, &stop));
        until(|| rows.taken() == [1]);
        stop.stop();
    });
}

#[test]
fn a_lane_that_waits_holds_up_no_other_and_what_comes_for_it_meanwhile_goes_once_it_has_ended() {
    let (rows, stop) = (Rows::default(), Stop::default());
    rows.held.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&rows, &stop));
        rows.queue(1, "ada");
        until(|| rows.taking.lock().unwrap().contains(&1));
        rows.queue(2, "bea");
        rows.queue(3, "ada");
        until(|| rows.taken() == [2]);
        rows.held.store(false, Ordering::SeqCst);
        until(|| rows.taken() == [2, 1, 3]);
        stop.stop();
    });
}

#[test]
fn a_stop_ends_a_lane_after_the_row_it_is_at() {
    let (rows, stop) = (Rows::default(), Stop::default());
    rows.held.store(true, Ordering::SeqCst);
    rows.queue(1, "ada");
    rows.queue(2, "ada");
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&rows, &stop));
        until(|| rows.taking.lock().unwrap().contains(&1));
        stop.stop();
        rows.held.store(false, Ordering::SeqCst);
    });
    assert_eq!(rows.taken(), [1]);
}

#[test]
fn a_pass_takes_every_lane_to_its_end_whatever_one_row_comes_to() {
    let rows = Rows::default();
    for (id, lane) in [(90, "ada"), (91, "ada"), (1, "ada"), (2, "bea")] {
        rows.queue(id, lane);
    }
    drain(&rows).unwrap();
    let mut taken = rows.taken();
    taken.sort_unstable();
    assert_eq!(taken, [1, 2, 90, 91]);
}

/// Runs of a lane, some of whose rows can't go with the others.
#[derive(Debug, Default)]
struct Runs {
    due: Vec<Run>,
    alone: Vec<i64>,
    taken: Mutex<Vec<Run>>,
}

impl Queue for Runs {
    fn tag(&self) -> &'static str {
        "test"
    }

    fn kicked(&self) -> Arc<Kick> {
        Arc::default()
    }

    fn recover(&self) -> Result<(), Fault> {
        Ok(())
    }

    fn now(&self) -> i64 {
        1_793_620_800
    }

    fn until_due(&self, _looked: i64) -> i64 {
        3600
    }

    fn due(&self) -> Result<Lanes, Fault> {
        Ok(Lanes::from([("ada".to_owned(), self.due.clone())]))
    }

    fn take(&self, run: &[i64]) -> Result<Run, Fault> {
        self.taken.lock().unwrap().push(run.to_vec());
        Ok(if run.len() > 1 { run.iter().filter(|id| self.alone.contains(id)).copied().collect() } else { Run::new() })
    }
}

#[test]
fn what_cant_go_with_its_run_goes_next_each_alone_and_then_the_rest() {
    let runs = Runs { due: vec![vec![1, 2, 3, 4], vec![5]], alone: vec![2, 4], ..Runs::default() };
    drain(&runs).unwrap();
    assert_eq!(*runs.taken.lock().unwrap(), [vec![1, 2, 3, 4], vec![2], vec![4], vec![5]]);
}
