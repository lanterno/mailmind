//! The IMAP gates: a job holds its account's gate, a held gate turns away a job that won't wait, a job never waits
//! inside a job, waiting jobs go in priority order, a job on two accounts takes both their gates together, and a job
//! that yields first stands aside only for a job a person waits on until its time is up, keeping its place ahead of
//! the rest.

#![allow(clippy::unwrap_used)]

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mm_mailbox::gates::{Gates, Priority, Refused, Wait, on_gate, on_gate_yielding, on_gates};
use mm_server::gates::AccountGates;

const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";
const CY: &str = "cy@example.test";

/// A gate held on a thread of its own, given back when this drops.
struct Holding(Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>);

impl Drop for Holding {
    fn drop(&mut self) {
        if let Some((release, holder)) = self.0.take() {
            let _ = release.send(());
            let _ = holder.join();
        }
    }
}

fn hold(gates: &Arc<AccountGates>, account: &'static str) -> Holding {
    let (release, released) = mpsc::channel::<()>();
    let (taken, is_taken) = mpsc::channel::<()>();
    let gates = gates.clone();
    let holder = thread::spawn(move || {
        let _ = on_gate(&*gates, account, Priority::Sync, Wait::Ever, || {
            let _ = taken.send(());
            let _ = released.recv();
        });
    });
    is_taken.recv().unwrap();
    Holding(Some((release, holder)))
}

#[test]
fn a_job_runs_with_its_gate_held_and_gives_it_back() {
    let gates = AccountGates::new();
    let seen = on_gate(&gates, ADA, Priority::Interactive, Wait::Ever, || (gates.held(ADA), gates.held(BEA)));
    assert_eq!(seen, Ok((true, false)));
    assert!(!gates.held(ADA));
}

#[test]
fn a_held_gate_turns_away_a_job_that_wont_wait_and_one_whose_wait_runs_out() {
    let gates = Arc::new(AccountGates::new());
    let release = hold(&gates, ADA);
    assert_eq!(on_gate(&*gates, ADA, Priority::Interactive, Wait::Not, || 1), Err(Refused::Busy));
    let waited = on_gate(&*gates, ADA, Priority::Interactive, Wait::For(Duration::from_millis(30)), || 1);
    assert_eq!(waited, Err(Refused::Busy));
    // Another account's gate is its own.
    assert_eq!(on_gate(&*gates, BEA, Priority::Interactive, Wait::Not, || 2), Ok(2));
    drop(release);
    assert_eq!(on_gate(&*gates, ADA, Priority::Interactive, Wait::Ever, || 3), Ok(3));
}

#[test]
fn a_job_on_two_accounts_holds_both_gates_and_waits_for_each() {
    let gates = Arc::new(AccountGates::new());
    let both = on_gates(&*gates, &[BEA, ADA], Priority::AfterUser, Wait::Not, || {
        (gates.held(ADA), gates.held(BEA), gates.holds(ADA), gates.holds(BEA), gates.held(CY))
    });
    assert_eq!(both, Ok((true, true, true, true, false)));
    assert!(!gates.held(ADA) && !gates.held(BEA) && !gates.holds(ADA) && !gates.holds(BEA));
    // Either one held keeps it out, and a third account's gate is no business of its.
    let release = hold(&gates, BEA);
    assert_eq!(on_gates(&*gates, &[ADA, BEA], Priority::AfterUser, Wait::Not, || 1), Err(Refused::Busy));
    assert!(!gates.held(ADA), "it took neither while it couldn't take both");
    assert_eq!(on_gates(&*gates, &[ADA, CY], Priority::AfterUser, Wait::Not, || 2), Ok(2));
    drop(release);
    assert_eq!(on_gates(&*gates, &[ADA, BEA], Priority::AfterUser, Wait::Not, || 3), Ok(3));
}

#[test]
fn two_jobs_on_the_same_two_accounts_named_the_other_way_round_never_wait_on_each_other() {
    let gates = Arc::new(AccountGates::new());
    let done = Arc::new(Mutex::new(0));
    let mut jobs = Vec::new();
    for pair in [[ADA, BEA], [BEA, ADA]] {
        for _ in 0..50 {
            let (gates, done) = (gates.clone(), done.clone());
            jobs.push(thread::spawn(move || {
                // While one holds both, a job on either alone waits too: each takes its turn.
                on_gates(&*gates, &pair, Priority::AfterUser, Wait::Ever, || {
                    assert!(gates.holds(ADA) && gates.holds(BEA));
                    *done.lock().unwrap() += 1;
                })
                .unwrap();
                on_gate(&*gates, pair[0], Priority::AfterUser, Wait::Ever, || *done.lock().unwrap() += 1).unwrap();
            }));
        }
    }
    for job in jobs {
        job.join().unwrap();
    }
    assert_eq!(*done.lock().unwrap(), 200);
}

#[test]
fn a_job_on_two_accounts_waiting_goes_before_a_later_one_on_either() {
    let gates = Arc::new(AccountGates::new());
    let release = hold(&gates, ADA);
    let order = Arc::new(Mutex::new(Vec::new()));
    let both = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gates(&*gates, &[ADA, BEA], Priority::AfterUser, Wait::Ever, || order.lock().unwrap().push("both"))
                .unwrap();
        })
    };
    thread::sleep(Duration::from_millis(30));
    // Bea's gate is free, but a job for it that came after waits behind the one that wants both.
    let bea = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate(&*gates, BEA, Priority::AfterUser, Wait::Ever, || order.lock().unwrap().push("bea")).unwrap();
        })
    };
    thread::sleep(Duration::from_millis(30));
    assert!(order.lock().unwrap().is_empty());
    drop(release);
    both.join().unwrap();
    bea.join().unwrap();
    assert_eq!(*order.lock().unwrap(), ["both", "bea"]);
}

#[test]
fn a_job_never_waits_on_a_gate_inside_a_job() {
    let gates = AccountGates::new();
    let inner = on_gate(&gates, ADA, Priority::Interactive, Wait::Ever, || {
        on_gate(&gates, BEA, Priority::Interactive, Wait::Ever, || 1)
    });
    assert_eq!(inner, Ok(Err(Refused::Nested)));
    let not_waiting = on_gate(&gates, ADA, Priority::Interactive, Wait::Ever, || {
        on_gate(&gates, BEA, Priority::Interactive, Wait::Not, || 1)
    });
    assert_eq!(not_waiting, Ok(Ok(1)));
}

#[test]
fn waiting_jobs_go_in_priority_order_then_in_the_order_they_came() {
    let gates = Arc::new(AccountGates::new());
    let release = hold(&gates, ADA);
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut waiting = Vec::new();
    for (name, priority) in
        [("sync", Priority::Sync), ("queued", Priority::AfterUser), ("click", Priority::Interactive)]
    {
        let (gates, order) = (gates.clone(), order.clone());
        waiting.push(thread::spawn(move || {
            on_gate(&*gates, ADA, priority, Wait::Ever, || order.lock().unwrap().push(name)).unwrap();
        }));
        thread::sleep(Duration::from_millis(30));
    }
    drop(release);
    for one in waiting {
        one.join().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["click", "queued", "sync"]);
}

#[test]
fn a_job_holds_its_accounts_gate_on_its_own_thread_only_while_it_runs() {
    let gates = Arc::new(AccountGates::new());
    assert!(!gates.holds(ADA));
    let inside = on_gate(&*gates, ADA, Priority::Interactive, Wait::Ever, || {
        let elsewhere = {
            let gates = gates.clone();
            thread::spawn(move || gates.holds(ADA)).join().unwrap()
        };
        (gates.holds(ADA), gates.holds(BEA), elsewhere)
    });
    assert_eq!(inside, Ok((true, false, false)));
    assert!(!gates.holds(ADA));
    // A job inside a job that won't wait holds both, and the outer one still holds its own once the inner one ends.
    let nested = on_gate(&*gates, ADA, Priority::Interactive, Wait::Ever, || {
        let inner = on_gate(&*gates, BEA, Priority::Interactive, Wait::Not, || (gates.holds(ADA), gates.holds(BEA)));
        (inner, gates.holds(ADA), gates.holds(BEA))
    });
    assert_eq!(nested, Ok((Ok((true, true)), true, false)));
}

#[test]
fn a_job_that_panics_holds_nothing_after() {
    let gates = AccountGates::new();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = on_gate(&gates, ADA, Priority::Interactive, Wait::Ever, || panic!("a bug"));
    }));
    assert!(panicked.is_err());
    assert!(!gates.holds(ADA) && !gates.held(ADA));
}

#[test]
fn a_job_that_yields_first_lets_a_job_asked_meanwhile_go_before_it() {
    let gates = Arc::new(AccountGates::new());
    let order = Arc::new(Mutex::new(Vec::new()));
    let started = Instant::now();
    let first = Duration::from_millis(400);
    let yielding = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate_yielding(&*gates, ADA, Priority::AfterUser, Wait::Ever, first, || {
                order.lock().unwrap().push(("try", started.elapsed()));
            })
            .unwrap();
        })
    };
    thread::sleep(Duration::from_millis(30));
    // A person's read asked after it, while it yields: the gate is free, and the read goes at once.
    assert!(!gates.held(ADA), "a job yielding holds nothing");
    let read = || order.lock().unwrap().push(("read", started.elapsed()));
    on_gate(&*gates, ADA, Priority::Interactive, Wait::Ever, read).unwrap();
    yielding.join().unwrap();
    let order = order.lock().unwrap();
    assert_eq!(order.iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["read", "try"]);
    assert!(order[1].1 >= first, "it ran only once its time to yield was up: {order:?}");
}

#[test]
fn a_job_that_has_yielded_waits_in_the_place_it_asked_in() {
    let gates = Arc::new(AccountGates::new());
    let release = hold(&gates, ADA);
    let order = Arc::new(Mutex::new(Vec::new()));
    let started = Instant::now();
    let first = Duration::from_millis(200);
    let yielding = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate_yielding(&*gates, ADA, Priority::AfterUser, Wait::Ever, first, || {
                order.lock().unwrap().push("try")
            })
            .unwrap();
        })
    };
    thread::sleep(Duration::from_millis(50));
    // While it yields, with the gate held, a job of its priority asks after it: from the end of the yield it waits
    // behind it, as it asked first.
    let later = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate(&*gates, ADA, Priority::AfterUser, Wait::Ever, || order.lock().unwrap().push("later")).unwrap();
        })
    };
    thread::sleep(first.saturating_sub(started.elapsed()) + Duration::from_millis(50));
    drop(release);
    yielding.join().unwrap();
    later.join().unwrap();
    assert_eq!(*order.lock().unwrap(), ["try", "later"]);
}

#[test]
fn a_background_job_asked_while_a_job_yields_waits_behind_it_or_is_turned_away() {
    let gates = Arc::new(AccountGates::new());
    let order = Arc::new(Mutex::new(Vec::new()));
    let first = Duration::from_millis(300);
    let yielding = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate_yielding(&*gates, ADA, Priority::AfterUser, Wait::Ever, first, || {
                order.lock().unwrap().push("try")
            })
            .unwrap();
        })
    };
    thread::sleep(Duration::from_millis(50));
    // The gate is free, but a background job that won't wait is turned away, as when a job holds the gate.
    assert!(!gates.held(ADA));
    assert_eq!(on_gate(&*gates, ADA, Priority::Maintenance, Wait::Not, || ()), Err(Refused::Busy));
    // One that waits, a sync's say, goes after the try; a person's read asked then goes before it.
    let sync = {
        let (gates, order) = (gates.clone(), order.clone());
        thread::spawn(move || {
            on_gate(&*gates, ADA, Priority::Sync, Wait::Ever, || order.lock().unwrap().push("sync")).unwrap();
        })
    };
    thread::sleep(Duration::from_millis(30));
    on_gate(&*gates, ADA, Priority::Interactive, Wait::Ever, || order.lock().unwrap().push("read")).unwrap();
    yielding.join().unwrap();
    sync.join().unwrap();
    assert_eq!(*order.lock().unwrap(), ["read", "try", "sync"]);
}

#[test]
fn a_job_that_yields_first_counts_its_wait_from_the_end_of_its_yield() {
    let gates = Arc::new(AccountGates::new());
    let first = Duration::from_millis(60);
    // On a free gate, a job that won't wait runs once its time to yield is up.
    let started = Instant::now();
    assert_eq!(on_gate_yielding(&*gates, ADA, Priority::AfterUser, Wait::Not, first, || 1), Ok(1));
    assert!(started.elapsed() >= first);
    // On a held one, it yields, then waits its wait, and is turned away.
    let release = hold(&gates, ADA);
    let started = Instant::now();
    let wait = Wait::For(Duration::from_millis(60));
    assert_eq!(on_gate_yielding(&*gates, ADA, Priority::AfterUser, wait, first, || 2), Err(Refused::Busy));
    assert!(started.elapsed() >= Duration::from_millis(120), "{:?}", started.elapsed());
    drop(release);
    // Inside a job it is refused, as any job that would wait there is.
    let inner = on_gate(&*gates, BEA, Priority::Interactive, Wait::Ever, || {
        on_gate_yielding(&*gates, ADA, Priority::AfterUser, Wait::Not, first, || 3)
    });
    assert_eq!(inner, Ok(Err(Refused::Nested)));
}
