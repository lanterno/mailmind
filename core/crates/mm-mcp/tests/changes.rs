//! What programs change: who may change which draft, which messages marking and filing change, how many changes an
//! hour, what the person is shown of them, and what their undo takes back.

#![allow(clippy::unwrap_used)]

mod fakes;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use fakes::{ADA, BOB, Desk, Moving, header, marker, mover, said, writer};
use mm_mcp::changes::{Changes, MOST_AN_HOUR, Standing};
use mm_mcp::consumers::Consumer;
use mm_mcp::ports::{Folder, Header, Letter, Made, Move};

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

/// A change of moves: its number, where they went, which messages, how it stands and whether it can be undone.
type Filed = (i64, Option<String>, Vec<i64>, Standing, bool);

impl World {
    fn write(&self, text: &str, over: Option<i64>) -> Result<i64, String> {
        let saved = self.changes.write(&self.watcher, &of(&[ADA]), &letter(text), over);
        saved.map(|saved| saved.draft).map_err(said)
    }

    /// What the person is shown: each change's subject, where its draft is there, and whether they can undo it.
    fn shown(&self) -> Vec<(i64, Option<String>, bool)> {
        let subject = |made: Made| match made {
            Made::Draft(draft) => draft.and_then(|draft| draft.subject),
            Made::Marks(_) | Made::Moves { .. } => None,
        };
        let listed = self.changes.listed().unwrap().into_iter();
        listed.map(|one| (one.change.id, subject(one.change.made), one.undoable)).collect()
    }

    /// The messages `keys`, as the tool finds them.
    fn messages(&self, keys: &[i64]) -> Vec<Header> {
        let mail = self.desk.mail.0.lock().unwrap();
        keys.iter().map(|key| mail[key].header.clone().unwrap()).collect()
    }

    fn mark(&self, keys: &[i64], read: Option<bool>, starred: Option<bool>) -> Result<Vec<i64>, String> {
        self.changes.mark(&marker("watcher", &[ADA, BOB]), &self.messages(keys), read, starred).map_err(said)
    }

    /// Whether message `key` is read, and starred.
    fn flags(&self, key: i64) -> (bool, bool) {
        let header = self.messages(&[key]).remove(0);
        (header.seen, header.flagged)
    }

    /// The person marks message `key` themselves, or moves it.
    fn touch(&self, key: i64, change: impl FnOnce(&mut Header)) {
        change(self.desk.mail.0.lock().unwrap().get_mut(&key).unwrap().header.as_mut().unwrap());
    }

    /// Each change of marks: its number, how many messages, how it stands and whether it can be undone.
    fn marked(&self) -> Vec<(i64, usize, Standing, bool)> {
        let listed = self.changes.listed().unwrap().into_iter();
        listed
            .map(|one| match one.change.made {
                Made::Marks(marks) => (one.change.id, marks.len(), one.standing, one.undoable),
                made => panic!("{made:?} is no marks"),
            })
            .collect()
    }

    /// File the messages `keys` to the folder called `to`, or archive them.
    fn file(&self, keys: &[i64], to: Option<&str>) -> Result<Vec<i64>, String> {
        let one = |one: Header| Move {
            account: one.account,
            message: one.key,
            message_id: one.message_id.unwrap(),
            from: one.folder,
        };
        let moves: Vec<Move> = self.messages(keys).into_iter().map(one).collect();
        let to =
            to.map(|name| Folder { name: format!("Work/{name}"), called: name.to_owned(), role: "custom".to_owned() });
        self.changes.file(&mover("watcher", &[ADA, BOB]), &moves, to.as_ref()).map_err(said)
    }

    /// The folder each message is in.
    fn folders(&self, keys: &[i64]) -> Vec<String> {
        self.messages(keys).into_iter().map(|one| one.folder).collect()
    }

    /// Each change of moves.
    fn filed(&self) -> Vec<Filed> {
        let listed = self.changes.listed().unwrap().into_iter();
        listed
            .map(|one| match one.change.made {
                Made::Moves { to, each } => {
                    (one.change.id, to, each.iter().map(|one| one.message).collect(), one.standing, one.undoable)
                }
                made => panic!("{made:?} is no moves"),
            })
            .collect()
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
    assert_eq!(said(world.changes.undo(99).unwrap_err()), "That change is no longer listed.");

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
        reads.mark(&world.watcher, &[header(1, ADA)], Some(true), None).map(drop),
    ] {
        assert!(said(refused.unwrap_err()).contains("only reads mail"));
    }
    let refused = said(reads.undo(1).unwrap_err());
    assert_eq!(refused, "This MailMind only reads mail, so it can\u{2019}t undo this.");
    let listed = reads.listed().unwrap();
    assert!(listed.len() == 1 && !listed[0].undoable, "shown, with no undo that would be refused");
    assert_eq!(world.desk.drafts.lock().unwrap().len(), 1);
}

#[test]
fn marking_changes_only_what_is_not_so_already_and_undoing_puts_back_only_that() {
    let world = world();
    for (key, account, seen, flagged) in [(1, ADA, false, false), (2, ADA, true, false), (3, BOB, false, true)] {
        world.desk.mail.put_header(Header { seen, flagged, ..header(key, account) });
    }
    assert_eq!(world.mark(&[1, 2, 3], Some(true), None), Ok(vec![1, 3]));
    assert_eq!([world.flags(1), world.flags(2), world.flags(3)], [(true, false), (true, false), (true, true)]);
    // One entry for each account, since each is its own to undo, and none for what changed nothing.
    assert_eq!(world.marked(), [(2, 1, Standing::Kept, true), (1, 1, Standing::Kept, true)]);
    assert_eq!(world.mark(&[1, 2, 3], Some(true), None), Ok(vec![]));
    assert_eq!(world.mark(&[2], None, Some(false)), Ok(vec![]));
    assert_eq!(world.marked().len(), 2);

    world.changes.undo(1).unwrap();
    assert_eq!([world.flags(1), world.flags(2), world.flags(3)], [(false, false), (true, false), (true, true)]);
    assert_eq!(world.marked()[1], (1, 1, Standing::Changed, false));
    assert!(said(world.changes.undo(1).unwrap_err()).starts_with("There is nothing left to undo"));

    // Both flags at once, where one message had one of them already.
    assert_eq!(world.mark(&[1, 2], Some(true), Some(true)), Ok(vec![1, 2]));
    assert_eq!(world.marked()[0], (3, 2, Standing::Kept, true));
    world.changes.undo(3).unwrap();
    assert_eq!([world.flags(1), world.flags(2)], [(false, false), (true, false)]);
}

#[test]
fn undoing_marks_leaves_what_the_person_changed_since() {
    let world = world();
    (1..=4).for_each(|key| world.desk.mail.put(key, ADA));
    world.mark(&[1, 2, 3, 4], Some(true), Some(true)).unwrap();
    world.touch(1, |one| one.seen = false);
    world.touch(2, |one| (one.seen, one.flagged) = (false, false));
    world.desk.mail.gone(3, 0);
    world.touch(4, |one| one.leaving = true);
    assert_eq!(world.marked(), [(1, 4, Standing::Kept, true)]);
    world.changes.undo(1).unwrap();
    assert_eq!((world.flags(1), world.flags(2)), ((false, false), (false, false)));
    // One on its way out is left until it has arrived, and then is still to undo.
    assert_eq!((world.flags(4), world.marked()[0].2), ((true, true), Standing::Changed));
    world.touch(4, |one| one.leaving = false);
    assert_eq!(world.marked(), [(1, 4, Standing::Kept, true)]);
    world.changes.undo(1).unwrap();
    assert_eq!(world.flags(4), (false, false));

    // Undone, it stays so, whatever the message is marked since: here by the person.
    world.touch(1, |one| one.seen = true);
    assert_eq!(world.marked(), [(1, 4, Standing::Changed, false)]);
    world.touch(1, |one| one.seen = false);

    world.mark(&[1], Some(true), None).unwrap();
    world.desk.mail.gone(1, 0);
    assert_eq!(world.marked()[0].2, Standing::Gone);
    assert_eq!(said(world.changes.undo(5).unwrap_err()), "Those messages are no longer there.");
}

#[test]
fn a_flag_a_later_change_gave_again_is_that_changes_alone_to_undo() {
    let world = world();
    world.desk.mail.put(1, ADA);
    world.mark(&[1], Some(true), Some(true)).unwrap();
    // The person takes the star off, and the program puts it back.
    world.touch(1, |one| one.flagged = false);
    world.mark(&[1], None, Some(true)).unwrap();
    assert_eq!(world.marked(), [(2, 1, Standing::Kept, true), (1, 1, Standing::Kept, true)]);
    world.changes.undo(1).unwrap();
    assert_eq!(world.flags(1), (false, true), "the star is the later change's");
    world.mark(&[1], Some(true), None).unwrap();
    let undoable = [(3, 1, Standing::Kept, true), (2, 1, Standing::Kept, true), (1, 1, Standing::Changed, false)];
    assert_eq!(world.marked(), undoable);
}

#[test]
fn marks_are_undone_for_a_day() {
    let world = world();
    world.desk.mail.put(1, ADA);
    world.mark(&[1], Some(true), None).unwrap();
    world.pass(24 * 3600);
    assert!(world.marked()[0].3);
    world.pass(1);
    assert_eq!(world.marked(), [(1, 1, Standing::Kept, false)]);
    assert!(said(world.changes.undo(1).unwrap_err()).starts_with("This was more than a day ago."));
    assert_eq!(world.flags(1), (true, false));
}

#[test]
fn each_message_marked_is_one_of_the_hours_changes_and_none_is_marked_where_they_would_not_all_fit() {
    let world = world();
    let keys: Vec<i64> = (1..=40).collect();
    keys.iter().for_each(|key| world.desk.mail.put(*key, ADA));
    *world.desk.refusing.lock().unwrap() = Some("the disk is full");
    assert_eq!(world.mark(&keys, Some(true), None), Err("the disk is full".to_owned()));
    *world.desk.refusing.lock().unwrap() = None;
    assert!(world.marked().is_empty(), "what wasn't marked leaves no record");
    for round in 0..4 {
        world.mark(&keys, Some(round % 2 == 0), None).unwrap();
    }
    world.mark(&keys[..1], Some(true), None).unwrap();
    let refused = world.mark(&keys, None, Some(true)).unwrap_err();
    assert!(refused.contains("200 changes in an hour"), "{refused}");
    assert_eq!(world.flags(1), (true, false), "none of them is marked");
    assert_eq!(world.mark(&keys[..39], None, Some(true)).unwrap().len(), 39, "those that fit are");
    assert!(world.mark(&keys[..1], None, Some(false)).is_err());
    world.pass(3600);
    assert_eq!(world.mark(&keys[..1], None, Some(false)), Ok(vec![1]));
}

#[test]
fn messages_filed_together_are_one_change_for_each_account_and_undoing_it_puts_them_back() {
    let world = world();
    [(1, ADA), (2, ADA), (3, BOB)].iter().for_each(|(key, account)| world.desk.mail.put(*key, account));
    assert_eq!(world.file(&[1, 2, 3], None), Ok(vec![1, 2, 3]));
    assert_eq!(world.folders(&[1, 2, 3]), ["Archive", "Archive", "Archive"]);
    assert_eq!(world.filed(), [(3, None, vec![3], Standing::Kept, true), (1, None, vec![1, 2], Standing::Kept, true)]);
    world.changes.undo(1).unwrap();
    assert_eq!(world.folders(&[1, 2, 3]), ["INBOX", "INBOX", "Archive"]);
    assert_eq!(world.filed()[1], (1, None, vec![1, 2], Standing::Changed, false));
    assert!(said(world.changes.undo(1).unwrap_err()).starts_with("There is nothing left to undo"));

    // The person reads the folder's own name, whatever its server calls it.
    assert_eq!(world.file(&[1], Some("Receipts")), Ok(vec![1]));
    assert_eq!(world.filed()[0], (4, Some("Receipts".to_owned()), vec![1], Standing::Kept, true));
    assert_eq!(world.file(&[], None), Ok(vec![]));
    world.pass(24 * 3600 + 1);
    assert!(!world.filed()[0].4);
    assert!(said(world.changes.undo(4).unwrap_err()).starts_with("This was more than a day ago."));
    assert_eq!(world.folders(&[1]), ["Work/Receipts"]);
}

#[test]
fn undoing_moves_leaves_what_was_moved_since_and_says_what_could_not_be_put_back() {
    let world = world();
    (1..=3).for_each(|key| world.desk.mail.put(key, ADA));
    world.file(&[1, 2, 3], None).unwrap();
    world.touch(1, |one| one.folder = "Trips".to_owned());
    world.desk.stuck.lock().unwrap().push(2);
    let refused = said(world.changes.undo(1).unwrap_err());
    assert!(refused.starts_with("1 of 2 were put back."), "{refused}");
    assert_eq!(world.folders(&[1, 2, 3]), ["Trips", "Archive", "INBOX"]);
    let refused = said(world.changes.undo(1).unwrap_err());
    assert!(refused.starts_with("Nothing was put back"), "{refused}");
    world.desk.stuck.lock().unwrap().clear();
    assert_eq!(world.filed()[0].3, Standing::Kept, "the one that is left can be asked for again");
    world.changes.undo(1).unwrap();
    assert_eq!(world.folders(&[1, 2, 3]), ["Trips", "INBOX", "INBOX"]);
}

#[test]
fn a_message_somebody_else_moved_meanwhile_is_no_change_of_the_programs() {
    let world = world();
    (1..=3).for_each(|key| world.desk.mail.put(key, ADA));
    world.desk.stuck.lock().unwrap().push(1);
    assert_eq!(world.file(&[1, 2, 3], None), Ok(vec![2, 3]));
    assert_eq!(world.filed(), [(2, None, vec![2, 3], Standing::Kept, true)]);
    assert_eq!(world.file(&[1], None), Ok(vec![]));
    assert_eq!(world.filed().len(), 1);
    *world.desk.refusing.lock().unwrap() = Some("the disk is full");
    assert_eq!(world.file(&[1], None), Err("the disk is full".to_owned()));
    assert_eq!(world.filed().len(), 1, "what wasn't filed leaves no record");
}
