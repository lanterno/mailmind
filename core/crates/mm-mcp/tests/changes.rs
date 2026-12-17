//! What programs change: who may change which draft, how many an hour, what the person is shown of it, and what their
//! undo takes back.

#![allow(clippy::unwrap_used)]

mod fakes;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use fakes::{ADA, BOB, Desk, Moving, said, writer};
use mm_mcp::changes::{Changes, MOST_AN_HOUR};
use mm_mcp::consumers::Consumer;
use mm_mcp::ports::Letter;

struct World {
    desk: Arc<Desk>,
    clock: Arc<Moving>,
    changes: Arc<Changes>,
    watcher: Consumer,
}

fn world() -> World {
    let (desk, clock) = (Arc::new(Desk::default()), Arc::new(Moving::default()));
    World { changes: fakes::changes(&desk, clock.clone()), desk, clock, watcher: writer("watcher", &[ADA]) }
}

fn letter(text: &str) -> Letter {
    Letter {
        account: ADA.to_owned(),
        answers: None,
        to: vec!["lin@example.test".to_owned()],
        cc: Vec::new(),
        subject: format!("About {text}"),
        text: text.to_owned(),
    }
}

fn of(accounts: &[&str]) -> Vec<String> {
    accounts.iter().map(|one| (*one).to_owned()).collect()
}

impl World {
    fn write(&self, text: &str, over: Option<i64>) -> Result<i64, String> {
        let saved = self.changes.write(&self.watcher, &of(&[ADA]), &letter(text), over);
        saved.map(|saved| saved.draft).map_err(said)
    }

    /// What the person is shown: each change's subject, where its draft is there, and whether they can undo it.
    fn shown(&self) -> Vec<(i64, Option<String>, bool)> {
        let listed = self.changes.listed().unwrap().into_iter();
        listed.map(|one| (one.change.id, one.change.draft.and_then(|draft| draft.subject), one.undoable)).collect()
    }

    fn pass(&self, seconds: i64) {
        self.clock.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

#[test]
fn a_program_changes_the_drafts_it_wrote_and_no_others() {
    let world = world();
    let one = world.write("one", None).unwrap();
    let other = writer("other", &[ADA]);
    for refused in [
        world.changes.write(&other, &of(&[ADA]), &letter("mine"), Some(one)).map(drop),
        world.changes.delete(&other, &of(&[ADA]), one),
        // Its own, in an account it may read no more.
        world.changes.delete(&world.watcher, &of(&[BOB]), one),
        world.changes.delete(&world.watcher, &of(&[ADA]), 99),
    ] {
        assert!(said(refused.unwrap_err()).contains("no such draft of yours"));
    }
    assert_eq!(world.write("two", Some(one)), Ok(one));
    assert_eq!(world.desk.letter(one).text, "two");

    world.desk.changed_by_the_person(one);
    assert!(world.write("three", Some(one)).unwrap_err().contains("theirs now"));
    let refused = world.changes.delete(&world.watcher, &of(&[ADA]), one).unwrap_err();
    assert!(said(refused).contains("theirs now"));
    assert_eq!(world.desk.letter(one).text, "two");
}

#[test]
fn a_program_makes_so_many_changes_an_hour_and_one_that_failed_is_none_of_them() {
    let world = world();
    *world.desk.refusing.lock().unwrap() = Some("the disk is full");
    assert_eq!(world.write("none", None), Err("the disk is full".to_owned()));
    *world.desk.refusing.lock().unwrap() = None;
    assert!(world.shown().is_empty());
    let one = world.write("0", None).unwrap();
    for n in 1..MOST_AN_HOUR {
        world.write(&n.to_string(), Some(one)).unwrap();
    }
    let refused = world.write("more", Some(one)).unwrap_err();
    assert!(refused.contains("200 changes in an hour"), "{refused}");
    assert!(said(world.changes.delete(&world.watcher, &of(&[ADA]), one).unwrap_err()).contains("200 changes"));
    let other = writer("other", &[ADA]);
    world.changes.write(&other, &of(&[ADA]), &letter("its own"), None).unwrap();
    world.pass(3600);
    assert_eq!(world.write("more", Some(one)), Ok(one));
}

#[test]
fn the_person_is_shown_each_draft_once_and_undoes_it_for_a_day_while_it_is_as_it_was_left() {
    let world = world();
    let one = world.write("one", None).unwrap();
    world.write("two", None).unwrap();
    world.pass(60);
    world.write("one again", Some(one)).unwrap();
    let subject = |text: &str| Some(format!("About {text}"));
    assert_eq!(world.shown(), [(1, subject("one again"), true), (2, subject("two"), true)]);

    world.changes.undo(1).unwrap();
    assert_eq!(world.shown(), [(1, None, false), (2, subject("two"), true)]);
    assert_eq!(said(world.changes.undo(1).unwrap_err()), "That draft is no longer there.");
    assert_eq!(said(world.changes.undo(99).unwrap_err()), "That draft is no longer there.");

    world.desk.changed_by_the_person(2);
    assert_eq!(world.shown()[1], (2, subject("two"), false));
    assert!(said(world.changes.undo(2).unwrap_err()).contains("You have changed this draft since."));

    let late = world.write("late", None).unwrap();
    world.pass(24 * 3600);
    assert!(world.shown()[0].2);
    world.pass(1);
    assert!(!world.shown()[0].2);
    assert!(said(world.changes.undo(4).unwrap_err()).contains("more than a day ago"));
    assert_eq!(world.desk.letter(late).text, "late");
    world.pass(30 * 24 * 3600);
    assert!(world.shown().is_empty());
}

#[test]
fn a_process_that_changes_no_mail_writes_and_undoes_nothing() {
    let world = world();
    world.write("one", None).unwrap();
    let reads = Changes::new(world.desk.clone(), None, world.clock.clone());
    assert!(!reads.writes() && world.changes.writes());
    for refused in [
        reads.write(&world.watcher, &of(&[ADA]), &letter("two"), None).map(drop),
        reads.delete(&world.watcher, &of(&[ADA]), 1),
    ] {
        assert!(said(refused.unwrap_err()).contains("only reads mail"));
    }
    let refused = said(reads.undo(1).unwrap_err());
    assert_eq!(refused, "This MailMind only reads mail, so it can\u{2019}t delete the draft.");
    let listed = reads.listed().unwrap();
    assert!(listed.len() == 1 && !listed[0].undoable, "shown, with no undo that would be refused");
    assert_eq!(world.desk.drafts.lock().unwrap().len(), 1);
}
