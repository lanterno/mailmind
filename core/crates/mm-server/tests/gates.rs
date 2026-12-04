//! The IMAP gates: a job holds its account's gate, a held gate turns away a job that won't wait, a job never waits
//! inside a job, waiting jobs go in priority order, and a job on two accounts takes both their gates together.

#![allow(clippy::unwrap_used)]

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use mm_mailbox::gates::{Gates, Priority, Refused, Wait, on_gate, on_gates};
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
