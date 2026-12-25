//! Reconcile's guards, against a directory of the test's own: a listing in doubt (an error, an incomplete or empty
//! listing, a large drop) changes nothing and raises the watch code; one absence marks a person, two in a row on two
//! days tombstone them; a tombstoned folder is deleted once its days are up, never under 7 and never by the run as the
//! install starts; a disabled person's App is closed and their folder kept; and an address the directory names that
//! isn't the one a folder is bound to closes it and never deletes it.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::Seams;
use mm_server::environment::Environment;
use mm_server::people::{ABSENT, IDENTITY_CONFLICT, People, PeopleParts, PersonId, REMOVED};
use mm_server::perimeter::Own;
use mm_server::person_outside::Reach;
use mm_server::reconcile::{PeopleDirectory, REFUSED, RETRIES, Reconcile, Reconciled, Run, retry_after, until_next};
use mm_stalwart::directory::{DirectoryError, Listing, Person};

const ISSUER: &str = "https://mail.example.test";
/// 2026-11-02T12:00:00Z.
const NOON: i64 = 1_793_620_800;
const DAY: i64 = 86_400;

/// A clock the test moves.
#[derive(Debug)]
struct Moved(Mutex<i64>);

impl Clock for Moved {
    fn now(&self) -> Moment {
        Moment::from_micros(*self.0.lock().unwrap() * 1_000_000)
    }
}

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Install(Mutex<HashMap<String, String>>);

impl Keychain for Install {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.0.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.0.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.0.lock().unwrap().remove(item).is_some())
    }
}

/// The directory as the test says it lists.
#[derive(Debug)]
struct Listed(Mutex<Result<Listing, DirectoryError>>);

impl Listed {
    fn set(&self, listed: Result<Listing, DirectoryError>) {
        *self.0.lock().unwrap() = listed;
    }
}

impl PeopleDirectory for Listed {
    fn list(&self) -> Result<Listing, DirectoryError> {
        self.0.lock().unwrap().clone()
    }
}

fn person(sub: &str) -> Person {
    Person { sub: sub.to_owned(), email: address(sub), admin: false, disabled: false, used: 0, quota: None }
}

fn address(sub: &str) -> String {
    format!("p{sub}@example.test")
}

fn whole(people: Vec<Person>) -> Result<Listing, DirectoryError> {
    Ok(Listing { people, complete: true })
}

/// An install in a folder of its own, with people bound and opened, a directory and reconcile over them.
struct World {
    dir: tempfile::TempDir,
    clock: Arc<Moved>,
    people: Arc<People>,
    listed: Arc<Listed>,
    reconcile: Reconcile,
    ended: Arc<Mutex<Vec<PersonId>>>,
}

impl World {
    /// An install whose people are the subjects `subs`, each signed in once (bound, their App open), and a
    /// directory that lists them all.
    fn new(subs: &[&str]) -> World {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("home")).unwrap();
        let key_file = dir.path().join("install-key");
        fs::write(&key_file, format!("{}\n", "5e".repeat(32))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&key_file, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let dist = dir.path().join("dist");
        fs::create_dir(&dist).unwrap();
        fs::write(dist.join("index.html"), "<meta name=\"csrf\" content=\"__CSRF_TOKEN__\">").unwrap();
        let clock = Arc::new(Moved(Mutex::new(NOON)));
        let install = Arc::new(Install::default());
        let parts = PeopleParts {
            home: dir.path().join("home"),
            environment: Environment::from_pairs([("MAILMIND_DB_KEY", "7c".repeat(32).as_str())]),
            install: install.clone(),
            key_file,
            dist,
            own: Own::loopback(8721),
            seams: Seams {
                clock: clock.clone(),
                outside: Arc::new(Open),
                keychain: install,
                sanitizer: Arc::new(mm_server::real::Sanitizing),
                mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
                local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
                sign_in: mm_server::account_tokens::SignInApps::default(),
                gate_time: Arc::new(mm_server::gates::Monotonic),
            },
            workers: false,
            reach: Reach::system(Vec::new()),
        };
        let people = Arc::new(People::open(parts).unwrap());
        for sub in subs {
            let id = people.id(ISSUER, sub);
            people.bind(&id, sub, &address(sub)).unwrap();
            people.person(&id).unwrap();
        }
        let listed = Arc::new(Listed(Mutex::new(whole(subs.iter().map(|s| person(s)).collect()))));
        let ended = Arc::new(Mutex::new(Vec::new()));
        let ending = ended.clone();
        let end_sessions = Arc::new(move |id: &PersonId| ending.lock().unwrap().push(id.clone()));
        let reconcile = Reconcile::new(people.clone(), Some(listed.clone()), ISSUER, end_sessions);
        World { dir, clock, people, listed, reconcile, ended }
    }

    fn id(&self, sub: &str) -> PersonId {
        self.people.id(ISSUER, sub)
    }

    fn folder(&self, sub: &str) -> PathBuf {
        self.people.folder(&self.id(sub))
    }

    fn open(&self, sub: &str) -> bool {
        self.people.get(&self.id(sub)).is_some()
    }

    fn list(&self, subs: &[&str]) {
        self.listed.set(whole(subs.iter().map(|s| person(s)).collect()));
    }

    fn run(&self) -> Reconciled {
        self.reconcile.run(Run::Nightly)
    }

    fn days_later(&self, days: i64) {
        *self.clock.0.lock().unwrap() += days * DAY;
    }

    fn refused(&self) -> bool {
        self.people.watch().contains(&REFUSED)
    }

    /// Every file in every person's folder that reconcile writes, so a refused run can be shown to have written none.
    fn marks(&self) -> Vec<PathBuf> {
        let root = self.dir.path().join("home").join("people");
        let mut found = Vec::new();
        for entry in fs::read_dir(root).unwrap() {
            for mark in [ABSENT, REMOVED, IDENTITY_CONFLICT] {
                let path = entry.as_ref().unwrap().path().join(mark);
                if path.exists() {
                    found.push(path);
                }
            }
        }
        found
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.people.close_all();
    }
}

const TEN: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

#[test]
fn a_listing_in_doubt_does_nothing_and_raises_the_watch_code() {
    let world = World::new(&["1", "2"]);
    let doubtful: [(Result<Listing, DirectoryError>, &str); 4] = [
        (whole(Vec::new()), "empty"),
        (Ok(Listing { people: vec![person("1")], complete: false }), "incomplete"),
        (Err(DirectoryError::Unreachable("Refused")), "unreachable"),
        (Err(DirectoryError::Refused("key_refused")), "refused"),
    ];
    for (listing, class) in doubtful {
        world.listed.set(listing);
        for _ in 0..3 {
            let done = world.run();
            assert_eq!(done.refused, Some(class));
            assert_eq!((done.absent, done.removed, done.deleted, done.disabled), (0, 0, 0, 0));
        }
        assert!(world.refused(), "{class}");
        assert!(world.marks().is_empty(), "{class}");
        assert!(world.open("1") && world.open("2"), "{class}");
        assert!(world.ended.lock().unwrap().is_empty());
    }
    // A listing trusted again lowers the code.
    world.list(&["1", "2"]);
    assert_eq!(world.run().refused, None);
    assert!(!world.refused());
}

#[test]
fn a_drop_of_more_than_one_in_five_does_nothing() {
    let world = World::new(&TEN);
    // Three of ten gone: more than two, a fifth of them.
    world.list(&TEN[3..]);
    assert_eq!(world.run().refused, Some("large_drop"));
    assert!(world.refused());
    assert!(world.marks().is_empty());
    // Two of ten is within it.
    world.list(&TEN[2..]);
    let done = world.run();
    assert_eq!((done.refused, done.absent), (None, 2));
    assert!(!world.refused());
}

/// The install's settings saying `json` in its `install` block.
fn install_settings(world: &World, json: &str) {
    fs::write(
        world.dir.path().join("home").join("mailmind.config.json"),
        format!(r#"{{"accounts": [], "install": {json}}}"#),
    )
    .unwrap();
}

#[test]
fn a_large_drop_still_closes_the_disabled_and_the_admin_may_accept_it() {
    let world = World::new(&["1", "2", "3", "4"]);
    // Two of four deleted at once: more than one, the floor for four.
    let mut disabled = person("3");
    disabled.disabled = true;
    world.listed.set(whole(vec![disabled.clone(), person("4")]));
    let done = world.run();
    assert_eq!((done.refused, done.disabled, done.absent), (Some("large_drop"), 1, 0));
    assert!(world.refused());
    assert!(!world.open("3"), "the disabled are closed whatever the drop");
    assert!(world.open("1") && world.open("2"));
    assert!(world.marks().is_empty());

    // An acceptance for a day gone by, or too far ahead, counts for nothing.
    for until in ["2026-11-01", "2026-11-10"] {
        install_settings(&world, &format!(r#"{{"accept_drop_until": "{until}"}}"#));
        assert_eq!(world.run().refused, Some("large_drop"), "{until}");
    }
    // The admin says the drop is real through tomorrow: the two are marked, then removed the next day.
    install_settings(&world, r#"{"accept_drop_until": "2026-11-03"}"#);
    let marked = world.run();
    assert_eq!((marked.refused, marked.absent), (None, 2));
    assert!(!world.refused());
    world.days_later(1);
    let removed = world.run();
    assert_eq!((removed.refused, removed.removed), (None, 2));
    assert!(world.people.removed(&world.id("1")) && world.people.removed(&world.id("2")));
    assert!(world.open("4"));
    // With them gone, the next nights are trusted without it.
    world.days_later(1);
    assert_eq!(world.run().refused, None);
}

#[test]
fn one_person_of_one_may_drop_but_not_into_an_empty_listing() {
    let world = World::new(&["1"]);
    // The listing still holds someone (the install's admin, say), and only the one person known is missing.
    world.listed.set(whole(vec![person("99")]));
    assert_eq!(world.run().absent, 1);
    world.listed.set(whole(Vec::new()));
    assert_eq!(world.run().refused, Some("empty"));
    assert!(!world.folder("1").join(REMOVED).exists());
}

#[test]
fn one_absence_marks_a_person_and_a_second_in_a_row_tombstones_them() {
    let world = World::new(&TEN);
    world.list(&TEN[1..]);
    let first = world.run();
    assert_eq!((first.absent, first.removed), (1, 0));
    assert!(world.folder("1").join(ABSENT).is_file());
    assert!(!world.people.removed(&world.id("1")));
    assert!(world.open("1"), "one absence closes nothing");

    world.days_later(1);
    let second = world.run();
    assert_eq!((second.absent, second.removed), (0, 1));
    assert!(world.people.removed(&world.id("1")));
    assert_eq!(fs::read_to_string(world.folder("1").join(REMOVED)).unwrap(), "2026-11-03");
    assert!(!world.folder("1").join(ABSENT).exists());
    assert!(!world.open("1"));
    assert_eq!(*world.ended.lock().unwrap(), vec![world.id("1")]);
    // The folder is kept, and the others are untouched.
    assert!(world.folder("1").join("mailmind.db").is_file());
    assert!(TEN[1..].iter().all(|sub| world.open(sub)));
    // Listed again, a tombstoned person stays removed.
    world.list(&TEN);
    world.run();
    assert!(world.people.removed(&world.id("1")));
}

#[test]
fn a_person_listed_again_before_the_tombstone_loses_the_absent_mark() {
    let world = World::new(&TEN);
    world.list(&TEN[1..]);
    world.run();
    world.list(&TEN);
    let back = world.run();
    assert_eq!(back.back, 1);
    assert!(!world.folder("1").join(ABSENT).exists());
    // Missing again, the count starts over: one absence, no tombstone.
    world.list(&TEN[1..]);
    assert_eq!(world.run().removed, 0);
    assert!(!world.people.removed(&world.id("1")));
}

#[test]
fn a_refused_run_between_two_absences_breaks_nothing_and_counts_nothing() {
    let world = World::new(&TEN);
    world.list(&TEN[1..]);
    world.run();
    world.listed.set(Err(DirectoryError::Unreachable("Refused")));
    world.days_later(1);
    world.run();
    assert!(!world.people.removed(&world.id("1")));
    world.list(&TEN[1..]);
    assert_eq!(world.run().removed, 1);
}

#[test]
fn absences_on_one_day_tombstone_no_one_however_many_runs_find_them() {
    let world = World::new(&TEN);
    world.list(&TEN[1..]);
    // The install restarted over and over: each start's run, and a nightly one, all on one day.
    for _ in 0..3 {
        let done = world.reconcile.run(Run::Start);
        assert_eq!(done.removed, 0);
    }
    assert_eq!(world.run().removed, 0);
    assert!(!world.people.removed(&world.id("1")));
    assert!(world.open("1"));
    assert!(world.ended.lock().unwrap().is_empty());
    // Still missing the next day, they are removed.
    world.days_later(1);
    assert_eq!(world.reconcile.run(Run::Start).removed, 1);
    assert!(world.people.removed(&world.id("1")));
}

#[test]
fn a_retention_of_0_in_the_config_keeps_a_removed_folder_7_days() {
    let world = World::new(&TEN);
    fs::write(
        world.dir.path().join("home").join("mailmind.config.json"),
        r#"{"accounts": [], "install": {"retention_days": 0}}"#,
    )
    .unwrap();
    world.list(&TEN[1..]);
    world.run();
    world.days_later(1);
    world.run();
    assert!(world.people.removed(&world.id("1")));

    world.days_later(6);
    assert_eq!(world.run().deleted, 0);
    assert!(world.folder("1").is_dir());
    world.days_later(1);
    // The run as the install starts never deletes.
    assert_eq!(world.reconcile.run(Run::Start).deleted, 0);
    assert!(world.folder("1").is_dir());
    assert_eq!(world.run().deleted, 1);
    assert!(!world.folder("1").exists());
    assert!(TEN[1..].iter().all(|sub| world.folder(sub).is_dir()));
}

#[test]
fn a_removed_folder_is_kept_30_days_when_the_config_says_nothing() {
    let world = World::new(&TEN);
    world.list(&TEN[1..]);
    world.run();
    world.days_later(1);
    world.run();
    world.days_later(29);
    assert_eq!(world.run().deleted, 0);
    world.days_later(1);
    assert_eq!(world.run().deleted, 1);
}

#[test]
fn a_tombstone_with_no_day_is_never_deleted() {
    let world = World::new(&TEN);
    fs::write(world.folder("1").join(REMOVED), "").unwrap();
    world.list(&TEN[1..]);
    world.days_later(400);
    assert_eq!(world.run().deleted, 0);
    assert!(world.folder("1").is_dir());
}

#[test]
fn a_disabled_person_is_closed_and_their_folder_kept() {
    let world = World::new(&["1", "2"]);
    let mut disabled = person("1");
    disabled.disabled = true;
    world.listed.set(whole(vec![disabled, person("2")]));
    let done = world.run();
    assert_eq!(done.disabled, 1);
    assert!(!world.open("1"));
    assert!(world.open("2"));
    assert_eq!(*world.ended.lock().unwrap(), vec![world.id("1")]);
    assert!(world.folder("1").join("mailmind.db").is_file());
    assert!(world.marks().is_empty());
    // Re-enabled, they open again as they sign in or the install starts.
    world.list(&["1", "2"]);
    assert_eq!(world.run().disabled, 0);
    assert_eq!(world.people.open_known(), 2);
    assert!(world.open("1"));
}

#[test]
fn another_address_for_a_person_closes_them_and_never_deletes() {
    let world = World::new(&TEN);
    let mut renamed = person("1");
    renamed.email = "eve@example.test".to_owned();
    let mut listed: Vec<Person> = TEN[1..].iter().map(|s| person(s)).collect();
    listed.push(renamed);
    world.listed.set(whole(listed.clone()));
    for _ in 0..3 {
        assert_eq!(world.run().conflicts, 1);
        world.days_later(40);
    }
    assert!(world.people.conflicted(&world.id("1")));
    assert!(!world.people.removed(&world.id("1")));
    assert!(world.folder("1").join("mailmind.db").is_file());
    assert!(!world.open("1"));
    assert!(world.ended.lock().unwrap().contains(&world.id("1")));
    // The install's start leaves it closed.
    assert_eq!(world.people.open_known(), 9);
    assert!(!world.open("1"));
    // Named by its own address again (any case), the mark goes.
    let mut back = person("1");
    back.email = address("1").to_uppercase();
    listed.pop();
    listed.push(back);
    world.listed.set(whole(listed));
    assert_eq!(world.run().conflicts, 0);
    assert!(!world.people.conflicted(&world.id("1")));
}

#[test]
fn without_a_directory_every_run_is_refused() {
    let world = World::new(&["1"]);
    let reconcile = Reconcile::new(world.people.clone(), None, ISSUER, Arc::new(|_: &PersonId| {}));
    assert_eq!(reconcile.run(Run::Nightly).refused, Some("no_api_key"));
    assert!(world.refused());
}

#[test]
fn the_nightly_run_is_due_at_three_utc_and_its_jitter_after() {
    let at = |seconds: i64| Moment::from_micros(seconds * 1_000_000);
    // 2026-11-02T12:00:00Z: the next is 15 hours on.
    assert_eq!(until_next(at(NOON), Duration::ZERO), Duration::from_secs(15 * 3600));
    // At 03:00 itself, the one after is a day on; a second before, a second.
    let three = NOON - 9 * 3600;
    assert_eq!(until_next(at(three), Duration::ZERO), Duration::from_secs(DAY as u64));
    assert_eq!(until_next(at(three - 1), Duration::ZERO), Duration::from_secs(1));
    assert_eq!(until_next(at(three - 1), Duration::from_secs(600)), Duration::from_secs(601));
}

#[test]
fn a_refused_run_is_tried_again_within_the_half_hour_and_then_waits_for_the_night() {
    let waits: Vec<Duration> = (0..).map_while(retry_after).collect();
    // Once soon, for a mail server that started beside this one.
    let seconds: Vec<u64> = waits.iter().map(Duration::as_secs).collect();
    assert_eq!(seconds, [15, 105, 4 * 60, 8 * 60, 16 * 60]);
    assert_eq!(waits.len(), RETRIES as usize);
    assert!(waits.iter().sum::<Duration>() <= Duration::from_secs(30 * 60));
}
