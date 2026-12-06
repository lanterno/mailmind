//! Sign-in sessions: they end after their idle time and their lifetime on a test clock, a person's eleventh ends the
//! oldest, a sign-in's rotation leaves the old id naming nothing, the cookies say what a browser must do with them, and
//! the rate limits' buckets empty and refill. Every person here is fictional.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use axum::http::{HeaderMap, HeaderValue};
use mm_kernel::seams::{Clock, Moment};
use mm_server::sessions::{COOKIE, IDLE, LIFETIME, PER_PERSON, RateLimit, Sessions, Wait};

const ADA: &str = "ada@example.test";
const BOB: &str = "bob@example.test";

/// A clock a test moves by hand.
#[derive(Debug, Default)]
struct TestClock(AtomicI64);

impl TestClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(i64::try_from(by.as_micros()).unwrap(), Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Moment {
        Moment::from_micros(1_800_000_000_000_000 + self.0.load(Ordering::SeqCst))
    }
}

fn sessions() -> (Arc<TestClock>, Sessions) {
    let clock = Arc::new(TestClock::default());
    (clock.clone(), Sessions::new(clock, COOKIE))
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_session_begun_is_found_with_its_person_and_a_token_of_its_own() {
    let (_, sessions) = sessions();
    let one = sessions.begin(ADA).unwrap();
    let two = sessions.begin(ADA).unwrap();
    let found = sessions.find(one.id.expose()).unwrap();
    assert_eq!(found.person, ADA);
    assert_eq!(found.csrf, one.session.csrf);
    assert_ne!(one.id.expose(), two.id.expose());
    assert_ne!(one.session.csrf, two.session.csrf);
    assert_eq!(one.id.expose().len(), 43);
    assert_eq!(found.csrf.len(), 43);
}

#[test]
fn only_the_ids_hash_is_kept_and_nothing_secret_prints() {
    let (_, sessions) = sessions();
    let begun = sessions.begin(ADA).unwrap();
    let id = begun.id.expose().to_owned();
    assert_eq!(begun.session.key.len(), 64);
    assert!(!begun.session.key.contains(&id));
    let printed = format!("{begun:?} {sessions:?}");
    assert!(!printed.contains(&id), "{printed}");
    assert!(!printed.contains(&begun.session.csrf), "{printed}");
}

#[test]
fn an_unknown_id_finds_nothing() {
    let (_, sessions) = sessions();
    sessions.begin(ADA).unwrap();
    assert!(sessions.find("A".repeat(43).as_str()).is_none());
    assert!(sessions.find("").is_none());
}

#[test]
fn a_session_unused_for_its_idle_time_ends() {
    let (clock, sessions) = sessions();
    let begun = sessions.begin(ADA).unwrap();
    clock.advance(IDLE - SECOND);
    assert!(sessions.find(begun.id.expose()).is_some());
    clock.advance(IDLE - SECOND);
    assert!(sessions.find(begun.id.expose()).is_some(), "each use starts the idle time again");
    clock.advance(IDLE);
    assert!(sessions.find(begun.id.expose()).is_none());
    assert_eq!(sessions.count(), 0, "an ended session is forgotten once asked for");
}

#[test]
fn a_session_in_use_still_ends_at_its_lifetime() {
    let (clock, sessions) = sessions();
    let begun = sessions.begin(ADA).unwrap();
    let mut used = Duration::ZERO;
    while used + IDLE / 2 < LIFETIME {
        clock.advance(IDLE / 2);
        used += IDLE / 2;
        assert!(sessions.find(begun.id.expose()).is_some(), "used {used:?} after it began");
    }
    clock.advance(LIFETIME - used);
    assert!(sessions.find(begun.id.expose()).is_none());
}

#[test]
fn a_clock_that_goes_back_ends_nothing() {
    let clock = Arc::new(TestClock::default());
    clock.advance(Duration::from_secs(3600));
    let sessions = Sessions::new(clock.clone(), COOKIE);
    let begun = sessions.begin(ADA).unwrap();
    clock.0.store(0, Ordering::SeqCst);
    assert!(sessions.find(begun.id.expose()).is_some());
}

#[test]
fn a_persons_session_beyond_the_cap_ends_their_oldest() {
    let (clock, sessions) = sessions();
    let bobs = sessions.begin(BOB).unwrap();
    let mut adas = Vec::new();
    for _ in 0..PER_PERSON {
        adas.push(sessions.begin(ADA).unwrap());
        clock.advance(SECOND);
    }
    assert!(adas.iter().all(|begun| sessions.find(begun.id.expose()).is_some()));
    let newest = sessions.begin(ADA).unwrap();
    assert!(sessions.find(adas[0].id.expose()).is_none(), "the oldest ended");
    assert!(adas[1..].iter().all(|begun| sessions.find(begun.id.expose()).is_some()));
    assert!(sessions.find(newest.id.expose()).is_some());
    assert!(sessions.find(bobs.id.expose()).is_some(), "another person's session is not theirs to end");
    assert_eq!(sessions.count(), PER_PERSON + 1);
}

#[test]
fn rotating_ends_the_old_id_and_begins_a_new_one() {
    let (_, sessions) = sessions();
    let old = sessions.begin(ADA).unwrap();
    let new = sessions.rotate(Some(old.id.expose()), ADA).unwrap();
    assert!(sessions.find(old.id.expose()).is_none());
    assert_eq!(sessions.find(new.id.expose()).unwrap().person, ADA);
    assert_ne!(new.session.csrf, old.session.csrf);
    let fresh = sessions.rotate(None, BOB).unwrap();
    assert_eq!(sessions.find(fresh.id.expose()).unwrap().person, BOB);
    assert_eq!(sessions.count(), 2);
}

#[test]
fn ending_one_a_persons_or_the_ended_ones() {
    let (clock, sessions) = sessions();
    let ada = sessions.begin(ADA).unwrap();
    let ada_too = sessions.begin(ADA).unwrap();
    let bob = sessions.begin(BOB).unwrap();
    assert_eq!(sessions.people(), [ADA, BOB]);
    assert!(sessions.end(ada.id.expose()));
    assert!(!sessions.end(ada.id.expose()));
    assert!(sessions.find(ada_too.id.expose()).is_some());
    assert_eq!(sessions.end_person(ADA), 1);
    assert!(sessions.find(ada_too.id.expose()).is_none());
    assert_eq!(sessions.people(), [BOB]);

    sessions.begin(ADA).unwrap();
    clock.advance(IDLE / 2);
    assert!(sessions.find(bob.id.expose()).is_some());
    clock.advance(IDLE / 2);
    assert_eq!(sessions.people(), [BOB], "an ended session names no one");
    assert_eq!(sessions.sweep(), 1);
    assert_eq!(sessions.count(), 1);
}

#[test]
fn ending_a_session_ends_its_streams() {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    runtime.block_on(async {
        let (_, sessions) = sessions();
        let ada = sessions.begin(ADA).unwrap();
        let bob = sessions.begin(BOB).unwrap();
        let adas = tokio::spawn(std::future::pending::<()>());
        let bobs = tokio::spawn(std::future::pending::<()>());
        assert!(sessions.hold_stream(ada.id.expose(), adas.abort_handle()));
        assert!(sessions.hold_stream(bob.id.expose(), bobs.abort_handle()));
        sessions.end_person(ADA);
        assert!(adas.await.unwrap_err().is_cancelled());
        assert!(!bobs.is_finished());

        let stray = tokio::spawn(std::future::pending::<()>());
        assert!(!sessions.hold_stream(ada.id.expose(), stray.abort_handle()), "no session to hold it");
        assert!(stray.await.unwrap_err().is_cancelled());
        bobs.abort();
    });
}

#[test]
fn the_cookie_and_the_one_that_clears_it() {
    let (_, sessions) = sessions();
    let begun = sessions.begin(ADA).unwrap();
    assert_eq!(
        sessions.cookie(&begun.id),
        format!("__Host-mm_session={}; Path=/; Secure; HttpOnly; SameSite=Lax", begun.id.expose())
    );
    assert_eq!(sessions.clearing_cookie(), "__Host-mm_session=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0");
    let named = Sessions::new(Arc::new(TestClock::default()), "mm_test_session");
    assert!(named.clearing_cookie().starts_with("mm_test_session=;"));
}

#[test]
fn the_id_is_read_from_the_requests_cookies() {
    let (_, sessions) = sessions();
    let begun = sessions.begin(ADA).unwrap();
    let id = begun.id.expose();
    let mut headers = HeaderMap::new();
    assert_eq!(sessions.id_in(&headers), None);
    headers.append("cookie", HeaderValue::from_static("theme=light"));
    headers.append("cookie", HeaderValue::from_str(&format!("other=1; __Host-mm_session={id}; last=2")).unwrap());
    assert_eq!(sessions.id_in(&headers), Some(id));

    for wrong in ["__Host-mm_session=short", "__Host-mm_session=", "mm_session=x"] {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static(wrong));
        assert_eq!(sessions.id_in(&headers), None, "{wrong}");
    }
    let mut headers = HeaderMap::new();
    headers.insert("cookie", HeaderValue::from_str(&format!("__Host-mm_session={}", "+".repeat(43))).unwrap());
    assert_eq!(sessions.id_in(&headers), None, "not an id this server draws");
}

#[test]
fn the_global_bucket_empties_after_its_burst_and_refills() {
    let clock = Arc::new(TestClock::default());
    let limit = RateLimit::new(clock.clone(), 5, Duration::from_secs(12));
    for _ in 0..5 {
        assert_eq!(limit.take(), Ok(()));
    }
    assert_eq!(limit.take(), Err(Wait(Duration::from_secs(12))));
    clock.advance(Duration::from_secs(5));
    let waited = limit.take().unwrap_err();
    assert_eq!(waited, Wait(Duration::from_secs(7)));
    assert_eq!(waited.seconds(), 7);
    clock.advance(Duration::from_secs(7));
    assert_eq!(limit.take(), Ok(()), "one token back after its interval");
    assert!(limit.take().is_err());
    clock.advance(Duration::from_secs(60));
    for _ in 0..5 {
        assert_eq!(limit.take(), Ok(()), "full again, and no fuller than the burst");
    }
    assert!(limit.take().is_err());
}

#[test]
fn each_key_has_a_bucket_of_its_own() {
    let clock = Arc::new(TestClock::default());
    let limit = RateLimit::new(clock.clone(), 30, Duration::from_secs(2));
    for _ in 0..30 {
        assert!(limit.take_for("ada-session").is_ok());
    }
    assert!(limit.take_for("ada-session").is_err());
    assert!(limit.take_for("bob-session").is_ok(), "another session's bucket is full");
    assert!(limit.take().is_ok(), "and so is everyone's");
    limit.forget("ada-session");
    assert!(limit.take_for("ada-session").is_ok(), "a forgotten bucket starts full");
}

#[test]
fn a_wait_rounds_up_to_whole_seconds() {
    assert_eq!(Wait(Duration::from_millis(1)).seconds(), 1);
    assert_eq!(Wait(Duration::from_millis(2500)).seconds(), 3);
    assert_eq!(Wait(Duration::from_secs(60)).seconds(), 60);
}
