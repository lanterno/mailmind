//! A zone by its IANA name, and the zone a person chose: the server's own until they choose one, the one they chose
//! from the moment they do, and the server's own again for "" or a name the system has no zone file of.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mm_kernel::seams::{Outside, Tripped};
use mm_kernel::zone::{Utc, Zone};
use mm_store::zone_file::{ChosenZone, named};

/// Opens anything, and keeps what it was asked to open.
#[derive(Debug, Default)]
struct Open {
    opened: Mutex<Vec<PathBuf>>,
}

impl Outside for Open {
    fn open(&self, path: &Path) -> Result<(), Tripped> {
        self.opened.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug)]
struct Closed;

impl Outside for Closed {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Err(Tripped("closed".into()))
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Err(Tripped("closed".into()))
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Err(Tripped("closed".into()))
    }
}

/// 2026-11-02 12:00 UTC, a Monday.
const NOON: i64 = 1_793_620_800;

#[test]
fn a_name_is_the_system_zone_file_of_that_name() {
    let tokyo = named("Asia/Tokyo", &Open::default()).unwrap();
    assert_eq!(tokyo.offset_at(NOON), 9 * 3600);
    let new_york = named("America/New_York", &Open::default()).unwrap();
    assert_eq!(new_york.offset_at(NOON), -5 * 3600, "standard time, the day after the clocks went back");
}

#[test]
fn a_name_the_system_has_no_file_of_or_that_isnt_one_is_none() {
    let outside = Open::default();
    for name in ["Mars/Olympus_Mons", "", "/etc/localtime", "../zoneinfo/UTC", "Asia/../UTC", "Asia//Tokyo", "./UTC"] {
        assert!(named(name, &outside).is_none(), "{name:?}");
    }
    let opened = outside.opened.lock().unwrap().clone();
    assert!(
        opened.iter().all(|path| path.starts_with("/usr/share/zoneinfo") && !path.to_string_lossy().contains("..")),
        "nothing opened outside the zone files: {opened:?}"
    );
}

#[test]
fn a_zone_file_the_outside_refuses_is_none() {
    assert!(named("Asia/Tokyo", &Closed).is_none());
}

#[test]
fn a_chosen_zone_is_the_servers_own_until_one_is_chosen_and_follows_each_choice() {
    let chosen = ChosenZone::new(Arc::new(Utc));
    assert_eq!(chosen.offset_at(NOON), 0);
    assert!(chosen.choose("Asia/Tokyo", &Open::default()));
    assert_eq!(chosen.offset_at(NOON), 9 * 3600);
    assert!(chosen.choose("America/New_York", &Open::default()));
    assert_eq!(chosen.offset_at(NOON), -5 * 3600);
    assert!(!chosen.choose("", &Open::default()), "no zone named");
    assert_eq!(chosen.offset_at(NOON), 0, "the server's own again");
}

#[test]
fn a_zone_the_system_has_no_file_of_leaves_the_servers_own() {
    let chosen = ChosenZone::new(Arc::new(Utc));
    assert!(chosen.choose("Asia/Tokyo", &Open::default()));
    assert!(!chosen.choose("Mars/Olympus_Mons", &Open::default()));
    assert_eq!(chosen.offset_at(NOON), 0);
}

#[test]
fn a_chosen_zone_shared_as_a_zone_changes_for_every_holder() {
    let chosen = Arc::new(ChosenZone::new(Arc::new(Utc)));
    let held: Arc<dyn Zone> = chosen.clone();
    chosen.choose("Asia/Tokyo", &Open::default());
    assert_eq!(held.offset_at(NOON), 9 * 3600);
}

#[test]
fn follows_take_turns_so_the_last_to_read_the_stored_zone_is_in_force() {
    // Two changes at once: the first follow reads the stored zone before the second change stores Tokyo, and without
    // turns would choose what it read after the second had followed.
    let chosen = Arc::new(ChosenZone::new(Arc::new(Utc)));
    let stored = Arc::new(Mutex::new(String::new()));
    let (read, was_read) = std::sync::mpsc::channel();
    let (go_on, may_go_on) = std::sync::mpsc::channel::<()>();
    let first = std::thread::spawn({
        let (chosen, stored) = (chosen.clone(), stored.clone());
        move || {
            chosen.follow(
                || {
                    let name = stored.lock().unwrap().clone();
                    read.send(()).unwrap();
                    may_go_on.recv().unwrap();
                    Some(name)
                },
                &Open::default(),
            )
        }
    });
    was_read.recv().unwrap();
    *stored.lock().unwrap() = "Asia/Tokyo".to_owned();
    let second = std::thread::spawn({
        let (chosen, stored) = (chosen.clone(), stored.clone());
        move || chosen.follow(|| Some(stored.lock().unwrap().clone()), &Open::default())
    });
    // The second waits its turn while the first holds it; then reads what is stored now.
    std::thread::sleep(std::time::Duration::from_millis(50));
    go_on.send(()).unwrap();
    first.join().unwrap();
    second.join().unwrap();
    assert_eq!(chosen.offset_at(NOON), 9 * 3600, "the stored zone, not the one the first read before it changed");
}

#[test]
fn a_follow_that_cant_read_the_stored_zone_changes_nothing() {
    let chosen = ChosenZone::new(Arc::new(Utc));
    chosen.choose("Asia/Tokyo", &Open::default());
    chosen.follow(|| None, &Open::default());
    assert_eq!(chosen.offset_at(NOON), 9 * 3600);
    chosen.follow(|| Some(String::new()), &Open::default());
    assert_eq!(chosen.offset_at(NOON), 0, "\"\" is the server's own");
}
