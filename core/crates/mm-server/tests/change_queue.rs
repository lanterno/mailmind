//! The change queue on the real store and the program's own gates (`queue_world`): a change applies once and to its own
//! copy, whatever its server does with it; a silence is waited out; a mark goes where its message goes; and one change
//! that fails, or one server that never answers, holds up nothing else. What each says is in docs/writes-and-undo.md.

#![allow(clippy::unwrap_used)]

mod queue_world;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_kernel::errors::{Failure, Kind, PANIC, READ_ONLY};
use mm_kernel::events::Topic;
use mm_kernel::seams::Moment;
use mm_mailbox::command::{Accepted, Outcome};
use mm_mailbox::command_ports::{self, Tx};
use mm_mailbox::commands::MailCommands;
use mm_mailbox::gates::Priority;
use mm_mailbox::marks::By;
use mm_mailbox::sync_ports::{GivenBack, MailboxEvent};
use mm_mailbox::undo::{self, Undone};
use mm_mailbox::workers::{Queue, Stop, run_forever};
use queue_world::{ADA, BEA, Doing, GONE, NOW, PROTON, Trouble, World, holding, number};
use serde_json::json;

const A: &str = "<a@example.test>";
const B: &str = "<b@example.test>";
/// What a server may offer: a MOVE, and to say where a copy landed.
const WAYS: [&[&str]; 4] = [&["MOVE", "UIDPLUS"], &["MOVE"], &["UIDPLUS"], &[]];

/// Where the message of these words is, once, and its flags. One flagged \Deleted is on its way out, as a server that
/// can't expunge one message alone leaves what is moved off a folder.
fn there(w: &World, words: &str) -> (String, u32, Vec<String>) {
    let mut at = w.server.at(ADA, words);
    at.retain(|(_, _, flags)| !flags.contains(&"\\Deleted".to_owned()));
    let [one] = &at[..] else { panic!("'{words}' is at {at:?}") };
    one.clone()
}

fn folder_of(w: &World, words: &str) -> String {
    there(w, words).0
}

fn another_client_moves(w: &World, from: &str, uid: u32, to: &str) {
    let (from, to) = (from.to_owned(), to.to_owned());
    w.server.another_client(&Doing::Move { account: ADA.to_owned(), from, uids: vec![uid], to });
}

fn another_client_flags(w: &World, folder: &str, uid: u32, flag: &str) {
    let (folder, flags) = (folder.to_owned(), vec![flag.to_owned()]);
    w.server.another_client(&Doing::Store { account: ADA.to_owned(), folder, uids: vec![uid], add: true, flags });
}

/// Whether it is starred on its server, and here.
fn is_starred(w: &World, words: &str) -> (bool, bool) {
    (there(w, words).2.contains(&"\\Flagged".to_owned()), w.row(ADA, words).flagged)
}

fn reversed(undone: &Result<Undone, Failure>) -> usize {
    undone.as_ref().map_or(0, |undone| undone.reversed)
}

// ── a change is of one copy ──

/// Its answer lost, the message is no longer in the folder: another copy of it that is stays where it is.
#[test]
fn a_move_tried_again_never_takes_the_other_copy_its_folder_holds() {
    for offers in WAYS {
        let w = holding(offers, &[A, A, B]);
        let (verb, trouble) =
            if offers.contains(&"MOVE") { ("MOVE", Trouble::DoneUnheard) } else { ("EXPUNGE", Trouble::Lost) };
        w.server.meets(ADA, verb, trouble);
        assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Queued, "{offers:?}");
        w.later(3600);
        w.passes();
        assert_eq!(folder_of(&w, "INBOX 2"), "INBOX", "{offers:?}");
        assert_eq!(folder_of(&w, "INBOX 1"), "Trash", "{offers:?}");
        assert_eq!((w.command(1).unwrap().state.as_str(), w.row(ADA, "INBOX 1").folder.as_str()), ("done", "Trash"));
    }
}

/// A sender used a Message-ID twice, and the older mail is where this one goes: never having got there, this one isn't
/// taken for it.
#[test]
fn a_move_tried_again_is_not_there_because_another_mail_under_its_message_id_is() {
    for offers in WAYS {
        let w = holding(offers, &[A, B]);
        w.server.holds(ADA, "Archive", &[A]);
        w.server.meets(ADA, if offers.contains(&"MOVE") { "MOVE" } else { "COPY" }, Trouble::Lost);
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
        w.passes();
        assert_eq!((folder_of(&w, "INBOX 1").as_str(), folder_of(&w, "Archive 2").as_str()), ("Archive", "Archive"));
        assert_eq!(reversed(&w.undone("g")), 1);
        assert_eq!((folder_of(&w, "Archive 2").as_str(), folder_of(&w, "INBOX 1").as_str()), ("Archive", "INBOX"));
    }
}

/// Two copies of one message on the move at once, on a server that has to copy: the second's landing isn't the first's.
#[test]
fn neither_of_two_copies_moved_at_once_is_taken_for_the_other() {
    let w = holding(&["UIDPLUS"], &[A, A]);
    w.server.meets(ADA, "COPY", Trouble::Lost);
    let (first, second) = (w.file("archive", "INBOX 1", "g"), w.file("archive", "INBOX 2", "h"));
    assert_eq!((w.tries(&first), w.tries(&second)), (Outcome::Queued, Outcome::Applied));
    w.passes();
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), folder_of(&w, "INBOX 2").as_str()), ("Archive", "Archive"));
}

/// A server that can't expunge one message alone leaves an original flagged \Deleted, and says nothing of where a copy
/// lands. A move whose message another client took first carries nothing over, and that original isn't taken for its
/// copy, and so listed again.
#[test]
fn a_move_that_carried_nothing_over_brings_back_no_original_on_its_way_out() {
    for cut_short in [false, true] {
        let w = holding(&[], &[A, A]);
        let to_clients = |words: &str, g: &str| w.files("move", w.row(ADA, words).pk, Some("Clients"), g).unwrap();
        assert_eq!(w.tries(&to_clients("INBOX 2", "g")), Outcome::Applied);
        assert_eq!(w.tries(&w.file("archive", "INBOX 2", "h")), Outcome::Applied);
        another_client_moves(&w, "INBOX", 1, "Trash");
        if cut_short {
            // Its first try asked for no copy.
            w.server.meets(ADA, "SELECT", Trouble::Lost);
        }
        w.tries(&to_clients("INBOX 1", "i"));
        w.passes();
        assert_eq!((folder_of(&w, "INBOX 2").as_str(), folder_of(&w, "INBOX 1").as_str()), ("Archive", "Trash"));
    }
}

/// A plain server carries \Deleted over with the message: another client's, on a message filed all the same, comes off
/// where it landed, or that folder's next expunge would take it. So it does where the answer was lost, or the server
/// wouldn't say what flags it had.
#[test]
fn what_was_flagged_deleted_as_it_was_filed_is_kept_where_it_went() {
    let unheard = |verb| Some((verb, Trouble::DoneUnheard));
    let unsaid = Some(("FETCH", Trouble::No));
    for (offers, met) in [
        (WAYS[0], None),
        (WAYS[1], None),
        (WAYS[2], None),
        (WAYS[0], unsaid),
        (WAYS[0], unheard("MOVE")),
        (WAYS[1], unheard("MOVE")),
        (WAYS[2], unheard("EXPUNGE")),
    ] {
        let w = holding(offers, &[A, B]);
        another_client_flags(&w, "INBOX", 1, "\\Deleted");
        if let Some((verb, trouble)) = met {
            w.server.meets(ADA, verb, trouble);
        }
        w.tries(&w.file("archive", "INBOX 1", "g"));
        w.later(61);
        w.passes();
        assert_eq!(there(&w, "INBOX 1"), ("Archive".to_owned(), 2, vec![]), "{offers:?} {met:?}");
    }
}

/// An Undo cut off as it took away the copy a move had left: that copy is on its way out, so the move, tried again,
/// doesn't remove the original for it.
#[test]
fn a_way_back_cut_short_never_costs_the_message() {
    let w = holding(&["UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "EXPUNGE", Trouble::Lost);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued, "copied, and the original still there");
    w.server.meets(ADA, "EXPUNGE", Trouble::Lost);
    assert!(w.undone("g").is_err(), "the original kept, and the copy flagged \\Deleted");
    w.passes();
    assert_eq!(folder_of(&w, "INBOX 1"), "Archive");
}

/// On a server with neither MOVE nor UIDPLUS the original stays flagged \Deleted until the folder's next expunge.
#[test]
fn a_move_whose_original_stays_flagged_deleted_is_done_and_taken_back_whole() {
    for back in ["undo", "discard"] {
        let w = holding(&[], &[A, B]);
        w.server.meets(ADA, "STORE", Trouble::DoneUnheard);
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
        w.later(61);
        if back == "undo" {
            assert_eq!(reversed(&w.undone("g")), 1);
        } else {
            assert!(w.discards(ADA, 1).unwrap().is_some());
        }
        w.reconcile(ADA, "INBOX");
        let row = w.row(ADA, "INBOX 1");
        assert_eq!((row.folder.as_str(), row.hidden), ("INBOX", None), "{back}");
        assert_eq!(there(&w, "INBOX 1"), ("INBOX".to_owned(), 1, vec![]), "{back}: no longer marked");
    }
    let w = holding(&[], &[A, B]);
    w.server.meets(ADA, "STORE", Trouble::DoneUnheard);
    w.tries(&w.file("archive", "INBOX 1", "g"));
    w.later(61);
    w.passes();
    assert_eq!((w.command(1).unwrap().state.as_str(), w.row(ADA, "INBOX 1").folder.as_str()), ("done", "Archive"));
}

/// Two mails under one Message-ID, on a server with no MOVE: a COPY of the first is lost before the server had it, and
/// another client files the second where it was going. That one isn't taken for the copy asked, by the next try nor by
/// the way back, so neither message is lost.
#[test]
fn a_copy_another_client_filed_is_not_taken_for_the_one_asked() {
    for offers in [&["UIDPLUS"][..], &[]] {
        for undo in [false, true] {
            let w = holding(offers, &[A, A, B]);
            w.server.meets(ADA, "COPY", Trouble::Lost);
            assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
            another_client_moves(&w, "INBOX", 2, "Archive");
            let first = if undo {
                assert_eq!(reversed(&w.undone("g")), 1);
                "INBOX"
            } else {
                w.passes();
                "Archive"
            };
            assert_eq!(folder_of(&w, "INBOX 1"), first, "{offers:?}, undone: {undo}");
            assert_eq!(folder_of(&w, "INBOX 2"), "Archive", "{offers:?}, undone: {undo}");
        }
    }
}

/// A folder a person may only read lets a COPY of its mail be made and nothing go: a move out of it is refused, and
/// leaves no copy where it was going.
#[test]
fn a_move_out_of_a_folder_one_may_only_read_leaves_no_copy_behind() {
    for offers in WAYS {
        let w = holding(offers, &[A, B]);
        w.server.lets_be_read_alone(ADA, "INBOX");
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Refused, "{offers:?}");
        assert_eq!(folder_of(&w, "INBOX 1"), "INBOX", "{offers:?}");
    }
}

// ── taken back ──

#[test]
fn an_undo_brings_back_the_copy_that_was_filed_where_its_folder_holds_two() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, A, B]);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Queued);
    assert_eq!(reversed(&w.undone("g")), 1);
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), folder_of(&w, "INBOX 2").as_str()), ("INBOX", "INBOX"));
    assert_eq!(w.row(ADA, "INBOX 1").folder, "INBOX");
}

/// The message goes back under a UID of its own, and its row goes with it: what is kept of it stays.
#[test]
fn a_row_follows_its_message_out_and_back() {
    for offers in WAYS {
        let w = holding(offers, &[A, B]);
        let pk = w.row(ADA, "INBOX 1").pk;
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
        assert_eq!((w.row(ADA, "INBOX 1").pk, w.row(ADA, "INBOX 1").folder.as_str()), (pk, "Archive"));
        assert_eq!(reversed(&w.undone("g")), 1);
        let back = w.row(ADA, "INBOX 1");
        assert_eq!((back.pk, back.folder.as_str(), back.hidden), (pk, "INBOX", None), "{offers:?}");
        assert_eq!(i64::from(there(&w, "INBOX 1").1), back.uid, "{offers:?}");
        assert_eq!(w.command(1).unwrap().param("undone"), Some(&json!(1)), "and what counts a person's week knows");
    }
}

/// Its way back landed unheard: asked again, it is done, not lost, and not copied twice.
#[test]
fn an_undo_whose_answer_was_lost_is_done_as_it_is_asked_again() {
    for (offers, verb) in [(&["MOVE", "UIDPLUS"][..], "MOVE"), (&["UIDPLUS"][..], "COPY")] {
        let w = holding(offers, &[A, B]);
        w.tries(&w.file("archive", "INBOX 1", "g"));
        w.server.meets(ADA, verb, Trouble::DoneUnheard);
        assert!(w.undone("g").is_err(), "it can't say it is done");
        if verb == "COPY" {
            // The original is there still: its server may be at the copy, so it isn't asked for another.
            assert!(w.undone("g").is_err());
            w.later(61);
        }
        assert_eq!(reversed(&w.undone("g")), 1, "{offers:?}");
        assert_eq!((folder_of(&w, "INBOX 1").as_str(), w.row(ADA, "INBOX 1").folder.as_str()), ("INBOX", "INBOX"));
    }
}

/// An entry that didn't go back stands where it stood, and is as old as it was: it never holds up what came after it,
/// nor outlives its day.
#[test]
fn an_undo_that_failed_stands_where_it_stood_until_its_day_is_over() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.tries(&w.file("archive", "INBOX 1", "g"));
    w.later(3600);
    w.tries(&w.file("trash", "INBOX 2", "h"));
    another_client_moves(&w, "Archive", 2, "Clients");
    let gone = w.undone("g").unwrap_err();
    assert!(matches!(gone, Failure::Problem(problem) if problem.kind == Kind::Conflict), "no one knows where it is");
    assert_eq!(w.undo.undo_last().unwrap().label.as_deref(), Some("Trashed"), "the last thing done is still the last");
    w.later(23 * 3600 + 1);
    let empty = w.undo.undo_last().unwrap_err();
    assert!(matches!(empty, Failure::Problem(problem) if problem.kind == Kind::NotFound));
}

/// One of a conversation's two copies dropped from the tray: the other's Undo is its own.
#[test]
fn a_discard_of_one_copy_leaves_the_others_undo() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, A, B]);
    for _ in 0..2 {
        w.server.meets(ADA, "LOGIN", Trouble::Lost);
    }
    let (first, second) = (w.file("archive", "INBOX 1", "g"), w.file("archive", "INBOX 2", "g"));
    assert_eq!((w.tries(&first), w.tries(&second)), (Outcome::Queued, Outcome::Queued));
    assert!(w.discards(ADA, number(&first)).unwrap().is_some());
    assert_eq!(reversed(&w.undone("g")), 1);
    w.passes();
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), folder_of(&w, "INBOX 2").as_str()), ("INBOX", "INBOX"));
}

/// Read here, and trashed before Proton had heard that it was: its Undo leaves it read.
#[test]
fn a_message_read_just_before_it_was_trashed_comes_back_read() {
    let w = World::new(&["MOVE", "UIDPLUS"]);
    w.server.holds(PROTON, "INBOX", &[A, B]);
    w.server.holds(PROTON, "Trash", &[]);
    w.sync(PROTON, &["INBOX", "Trash"]);
    let pk = w.row(PROTON, "INBOX 1").pk;
    let read = w.marks(pk, "seen", true).unwrap();
    let trashed = w.files("trash", pk, None, "g").unwrap();
    assert_eq!((w.tries(&trashed), w.tries(&read)), (Outcome::Applied, Outcome::Applied));
    assert_eq!(reversed(&w.undone("g")), 1);
    assert_eq!(w.server.at(PROTON, "INBOX 1"), [("INBOX".to_owned(), 3, vec!["\\Seen".to_owned()])]);
    assert!(w.row(PROTON, "INBOX 1").seen);
}

/// Two swept messages under one Message-ID both come back, and are said to: each is found by a UID of its own.
#[test]
fn an_undo_of_a_sweep_brings_back_two_messages_under_one_message_id() {
    let w = holding(&["MOVE", "UIDPLUS"], &[B]);
    w.server.arrives(ADA, "Trash", A, "swept one");
    w.server.arrives(ADA, "Trash", A, "swept two");
    let swept = json!({"kind": "sweep_back", "account": ADA, "src_folder": "INBOX", "dest_folder": "Trash",
                       "message_id": A, "label": "Swept junk"});
    let now = Moment::from_micros(NOW * 1_000_000);
    command_ports::write(&*w.database, |tx| undo::push(tx, &[swept.clone(), swept.clone()], "sweep:1", now)).unwrap();
    assert_eq!(reversed(&w.undone("sweep:1")), 2);
    assert_eq!((folder_of(&w, "swept one").as_str(), folder_of(&w, "swept two").as_str()), ("INBOX", "INBOX"));

    // One of two that has left the Trash by another client's doing isn't said to be back because the other is.
    let w = holding(&["MOVE", "UIDPLUS"], &[B]);
    w.server.arrives(ADA, "Trash", A, "swept one");
    command_ports::write(&*w.database, |tx| undo::push(tx, &[swept.clone(), swept.clone()], "sweep:1", now)).unwrap();
    let undone = w.undone("sweep:1").unwrap();
    assert_eq!((undone.reversed, undone.failed), (1, 1));

    // Nor is one filed on from there, on a server that leaves its original in the Trash, flagged \Deleted.
    let w = holding(&[], &[B]);
    w.server.arrives(ADA, "Trash", A, "swept one");
    let (account, folder, uids) = (ADA.to_owned(), "Trash".to_owned(), vec![2]);
    w.server.another_client(&Doing::Store { account, folder, uids, add: true, flags: vec!["\\Deleted".to_owned()] });
    command_ports::write(&*w.database, |tx| undo::push(tx, &[swept], "sweep:1", now)).unwrap();
    assert!(w.undone("sweep:1").is_err());
    assert_eq!(w.server.at(ADA, "swept one").len(), 1, "in the Trash alone, on its way out");
}

/// Proton marks what lands in Trash read. An Undo takes that off, whether or not the trash's answer was heard, and
/// leaves read what was read before.
#[test]
fn a_message_comes_back_from_protons_trash_as_read_as_it_was() {
    for (how, read) in [
        ("heard", false),
        ("undone unheard", false),
        ("tried again, then undone", false),
        ("heard", true),
        ("undone unheard", true),
        ("tried again, then undone", true),
    ] {
        let w = World::new(&["MOVE", "UIDPLUS"]);
        w.server.holds(PROTON, "INBOX", &[A, B]);
        w.server.holds(PROTON, "Trash", &[]);
        w.sync(PROTON, &["INBOX", "Trash"]);
        if read {
            let accepted = w.marks(w.row(PROTON, "INBOX 1").pk, "seen", true).unwrap();
            assert_eq!(w.tries(&accepted), Outcome::Applied);
        }
        if how != "heard" {
            w.server.meets(PROTON, "MOVE", Trouble::DoneUnheard);
        }
        let trashed = w.files("trash", w.row(PROTON, "INBOX 1").pk, None, "g").unwrap();
        w.tries(&trashed);
        if how.starts_with("tried") {
            w.later(61);
            w.passes();
        }
        assert_eq!(reversed(&w.undone("g")), 1, "{how}");
        let flags = if read { vec!["\\Seen".to_owned()] } else { vec![] };
        assert_eq!(w.server.at(PROTON, "INBOX 1"), [("INBOX".to_owned(), 3, flags)], "{how}, read: {read}");
        assert_eq!(w.row(PROTON, "INBOX 1").seen, read, "{how}");
    }
}

/// Filed again since on a server that can't expunge, so what is left where it first went is on its way out: an Undo of
/// that first filing finds nothing to bring back.
#[test]
fn an_undo_brings_back_no_copy_on_its_way_out() {
    let w = holding(&[], &[A, B]);
    assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Applied);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "h")), Outcome::Applied);
    assert!(matches!(w.undone("g"), Err(Failure::Problem(problem)) if problem.kind == Kind::Conflict));
    assert_eq!(folder_of(&w, "INBOX 1"), "Archive");
}

/// Its answer lost, and its message taken elsewhere since by another client: a Discard is done with it, as its next try
/// would have been, and leaves no row that stands for nothing.
#[test]
fn a_discard_of_a_move_whose_message_is_nowhere_leaves_nothing_hidden() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    let trashed = w.file("trash", "INBOX 1", "g");
    assert_eq!(w.tries(&trashed), Outcome::Queued);
    another_client_moves(&w, "Trash", 2, "Clients");
    assert!(w.discards(ADA, number(&trashed)).is_err(), "not while its server may be at it");
    w.later(61);
    assert!(w.discards(ADA, number(&trashed)).unwrap().is_some());
    assert_eq!((w.shown(ADA, "INBOX 1"), w.queue()), (vec![], vec![(1, "trash".to_owned(), "done".to_owned())]));
}

// ── a server that says nothing ──

/// It may be at the move still: only what it has done for certain is said, and nothing is asked of it twice.
#[test]
fn an_undo_in_a_silence_says_it_is_done_only_where_the_message_is_back() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::StillAt);
    let trashed = w.file("trash", "INBOX 1", "g");
    assert_eq!(w.tries(&trashed), Outcome::Queued);
    assert!(w.undone("g").is_err(), "the message is where it was, and may leave yet");
    assert!(w.discards(ADA, number(&trashed)).is_err(), "nor can the tray drop it");
    assert_eq!(w.row(ADA, "INBOX 1").hidden, Some(number(&trashed)), "its change waits, as it was");
    w.passes();
    assert_eq!(w.server.heard().iter().filter(|said| said.starts_with("MOVE")).count(), 1, "asked once");
    w.server.finish();
    assert_eq!(reversed(&w.undone("g")), 1, "it has left, so the way back is sure, though the minute isn't over");
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), w.row(ADA, "INBOX 1").folder.as_str()), ("INBOX", "INBOX"));
}

/// `filed` tried, and its `group` undone while that try is on the gate: what each came to.
fn undone_behind(w: &World, filed: &Accepted, group: &str) -> (Outcome, Result<Undone, Failure>) {
    let pressed = Arc::new(AtomicBool::new(false));
    let undo_waits = pressed.clone();
    w.server.between(Some(Arc::new(move || {
        while !undo_waits.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
    })));
    let came = std::thread::scope(|scope| {
        let trying = scope.spawn(|| w.tries(filed));
        std::thread::sleep(Duration::from_millis(50));
        let undoing = scope.spawn(|| w.undone(group));
        std::thread::sleep(Duration::from_millis(50));
        pressed.store(true, Ordering::SeqCst);
        (trying.join().unwrap(), undoing.join().unwrap())
    });
    w.server.between(None);
    came
}

/// Filed from the list it was in while the Undo that takes it out of there is at its server: it goes on from where the
/// Undo leaves it, listed nowhere until it has, and is where it was to go if that is there.
#[test]
fn a_message_filed_as_its_undo_is_at_the_server_goes_on_from_there() {
    for (kind, to, goes) in [("trash", None, "Trash"), ("move", Some("INBOX"), "INBOX")] {
        let w = Arc::new(holding(&["MOVE", "UIDPLUS"], &[A, B]));
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
        let (within, filed) = (Arc::downgrade(&w), Arc::new(Mutex::new(None)));
        let filing = filed.clone();
        w.server.between(Some(Arc::new(move || {
            let Some(w) = within.upgrade() else { return };
            let file = || w.files(kind, w.row(ADA, "INBOX 1").pk, to, "h").unwrap();
            filing.lock().unwrap().get_or_insert_with(file);
        })));
        assert!(w.undone("g").is_ok());
        w.server.between(None);
        let filed = filed.lock().unwrap().take().unwrap();
        let row = w.row(ADA, "INBOX 1");
        assert_eq!((row.folder.as_str(), row.hidden), ("INBOX", Some(number(&filed))));
        assert_eq!(w.tries(&filed), Outcome::Applied);
        let row = w.row(ADA, "INBOX 1");
        assert_eq!((folder_of(&w, "INBOX 1").as_str(), row.folder.as_str(), row.hidden), (goes, goes, None));
    }
}

/// The Undo pressed while the try waits on a slow server has the gate as that try gives up.
#[test]
fn an_undo_pressed_while_the_try_waits_is_no_surer() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::StillAt);
    let (tried, undone) = undone_behind(&w, &w.file("trash", "INBOX 1", "g"), "g");
    assert_eq!((tried, undone.is_err()), (Outcome::Queued, true));
    w.server.finish();
    assert_eq!(reversed(&w.undone("g")), 1);
    assert_eq!(folder_of(&w, "INBOX 1"), "INBOX");
}

/// Left to the worker, a move its account has no folder for is given back, and leaves nothing in the tray to ask again.
#[test]
fn the_worker_leaves_nothing_to_retry_where_there_is_no_folder() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.file("junk", "INBOX 1", "g")), Outcome::Queued);
    w.later(20);
    w.passes();
    assert_eq!((w.queue(), w.row(ADA, "INBOX 1").hidden), (vec![], None));
}

/// The try found that the account has no Junk, and gave the message back: the Undo behind it has nothing left to do,
/// and stands in the way of no other.
#[test]
fn an_undo_pressed_as_the_try_finds_no_folder_is_done() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "before")), Outcome::Applied);
    let (tried, undone) = undone_behind(&w, &w.file("junk", "INBOX 2", "g"), "g");
    assert_eq!((tried, reversed(&undone)), (Outcome::NoFolder, 1));
    assert_eq!(w.row(ADA, "INBOX 2").hidden, None);
    assert!(w.said().contains(&undo_gone("g")));
    assert_eq!(reversed(&w.undo.undo_last()), 1);
    assert_eq!(folder_of(&w, "INBOX 1"), "INBOX");
}

/// A clock that was a day ahead as its server went silent, and is put right.
#[test]
fn a_silence_lasts_a_minute_whatever_the_clock_does() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.later(86_400);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
    w.later(-86_400);
    w.commands.release(ADA).unwrap();
    w.passes();
    assert_eq!(w.command(1).unwrap().state, "done");
}

/// A login the server never answered reached nothing, so nothing is in doubt. Its change waits a minute all the same,
/// rather than hold the account's gate for as long as the worker would wait, unless the server answers someone.
#[test]
fn a_change_whose_login_went_unanswered_leaves_the_gate_to_others_for_a_minute() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "LOGIN", Trouble::StillAt);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
    let filed = w.command(1).unwrap();
    assert_eq!((filed.begun, filed.silent_until, filed.next_attempt_at), (false, 0, NOW + 60));
    w.server.heard();
    w.passes();
    assert_eq!((w.server.heard(), folder_of(&w, "INBOX 1").as_str()), (vec![], "INBOX"));
    w.commands.release(ADA).unwrap();
    w.passes();
    assert_eq!(folder_of(&w, "INBOX 1"), "Archive");
}

/// The process ends while its server says nothing to a change, and starts again: the change is left alone for as long
/// as after a silence, so a COPY the server is at still isn't asked for twice, and an Undo is no surer than it was.
#[test]
fn a_silence_is_waited_out_though_the_process_starts_again() {
    for (offers, verb) in [(&["UIDPLUS"][..], "COPY"), (&["MOVE", "UIDPLUS"][..], "MOVE")] {
        let w = Arc::new(holding(offers, &[A, B]));
        w.server.meets(ADA, verb, Trouble::StillAt);
        // The database as each command left it, the last of them the one its server says nothing to.
        let left: Arc<Mutex<Vec<u8>>> = Arc::default();
        let (within, kept) = (Arc::downgrade(&w), left.clone());
        w.server.between(Some(Arc::new(move || {
            if let Some(w) = within.upgrade() {
                *kept.lock().unwrap() = w.left();
            }
        })));
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
        w.server.between(None);
        w.starts_again(&left.lock().unwrap());
        w.passes();
        assert!(w.undone("g").is_err(), "{verb}: its server may be at it still");
        w.server.finish();
        w.later(61);
        w.passes();
        assert_eq!(folder_of(&w, "INBOX 1"), "Archive", "{verb}: once");
        assert_eq!(reversed(&w.undone("g")), 1);
        assert_eq!(folder_of(&w, "INBOX 1"), "INBOX");
    }
}

/// An Undo of several on an account whose server says nothing waits for it once, and the rest of what it takes back
/// goes: what didn't go back is on the stack again.
#[test]
fn an_undo_of_many_waits_for_a_silent_server_once() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B, "<c@example.test>"]);
    w.server.holds(BEA, "INBOX", &["<d@example.test>"]);
    w.server.holds(BEA, "Archive", &[]);
    w.sync(BEA, &["INBOX", "Archive"]);
    for words in ["INBOX 1", "INBOX 2", "INBOX 3"] {
        assert_eq!(w.tries(&w.file("archive", words, "g")), Outcome::Applied);
    }
    let beas = w.files("archive", w.row(BEA, "INBOX 1").pk, None, "g").unwrap();
    assert_eq!(w.tries(&beas), Outcome::Applied);
    for _ in 0..3 {
        w.server.meets(ADA, "LOGIN", Trouble::StillAt);
    }
    w.server.heard();
    let undone = w.undone("g").unwrap();
    assert_eq!((undone.reversed, undone.failed), (1, 3), "Bea's");
    let logins = w.server.heard().into_iter().filter(|heard| heard.starts_with("LOGIN") && heard.contains(ADA)).count();
    assert_eq!(logins, 1);
    w.server.meets_nothing(ADA);
    assert_eq!(reversed(&w.undone("g")), 3);
}

/// A connection that drops with many going back sends each back alone, on another; one that drops then costs the one it
/// dropped on alone; and one that never reached its server needs none.
#[test]
fn an_undo_of_many_goes_on_past_a_dropped_connection() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B, "<c@example.test>"]);
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
    for words in ["INBOX 2", "INBOX 3"] {
        assert_eq!(w.tries(&w.file("archive", words, "g")), Outcome::Applied);
    }
    w.server.meets(ADA, "MOVE", Trouble::Lost);
    w.server.meets(ADA, "MOVE", Trouble::Lost);
    let undone = w.undone("g").unwrap();
    assert_eq!((undone.reversed, undone.failed), (2, 1));
    assert_eq!(reversed(&w.undone("g")), 1);
    assert!(["INBOX 1", "INBOX 2", "INBOX 3"].iter().all(|words| folder_of(&w, words) == "INBOX"));
}

// ── marks ──

/// Star, then take it off, before either has gone: only the last is asked of the server, and what a refusal puts back
/// is what stood before both.
#[test]
fn a_newer_mark_takes_the_older_ones_place() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    let (starred, unstarred) = (w.mark("INBOX 1", "flagged", true), w.mark("INBOX 1", "flagged", false));
    assert_eq!(w.queue().len(), 1, "one mark of the flag on its way");
    assert_eq!((w.tries(&unstarred), w.tries(&starred)), (Outcome::Applied, Outcome::Cancelled));
    assert_eq!(is_starred(&w, "INBOX 1"), (false, false));

    let (_, unstarred) = (w.mark("INBOX 1", "flagged", true), w.mark("INBOX 1", "flagged", false));
    w.server.meets(ADA, "STORE", Trouble::No);
    assert_eq!(w.tries(&unstarred), Outcome::Refused);
    assert_eq!(is_starred(&w, "INBOX 1"), (false, false), "as the server has it, which never had the star");

    // One of another flag keeps its own place.
    for marked in [w.mark("INBOX 1", "flagged", true), w.mark("INBOX 1", "seen", true)] {
        assert_eq!(w.tries(&marked), Outcome::Applied);
    }
    let row = w.row(ADA, "INBOX 1");
    assert!(row.flagged && row.seen);
    assert_eq!(there(&w, "INBOX 1").2, ["\\Flagged", "\\Seen"]);
}

/// Marked again while the first mark's try waits on a server that says nothing: the newer waits that silence out too,
/// or what the server is at would undo it.
#[test]
fn a_newer_mark_waits_out_the_silence_the_older_one_met() {
    let w = Arc::new(holding(&["MOVE", "UIDPLUS"], &[A, B]));
    w.server.meets(ADA, "STORE", Trouble::StillAt);
    let read = w.mark("INBOX 1", "seen", true);
    let (within, unread) = (Arc::downgrade(&w), Arc::new(std::sync::Mutex::new(None)));
    let marked = unread.clone();
    w.server.between(Some(Arc::new(move || {
        // As the server has the first one's STORE.
        if let Some(w) = within.upgrade().filter(|w| w.command(1).is_some_and(|read| read.begun)) {
            marked.lock().unwrap().get_or_insert_with(|| w.mark("INBOX 1", "seen", false));
        }
    })));
    assert_eq!(w.tries(&read), Outcome::Queued);
    w.server.between(None);
    let unread = unread.lock().unwrap().take().unwrap();
    assert_eq!(w.tries(&unread), Outcome::Queued, "left alone for now");
    w.server.finish();
    w.later(60);
    w.passes();
    assert_eq!((there(&w, "INBOX 1").2, w.row(ADA, "INBOX 1").seen), (vec![], false));
}

/// Marked again as the first mark's session opens: that one has nothing left to ask, so nothing it asked can land late
/// over the newer.
#[test]
fn a_mark_whose_place_is_taken_as_its_session_opens_is_never_sent() {
    let w = Arc::new(holding(&["MOVE", "UIDPLUS"], &[A, B]));
    let read = w.mark("INBOX 1", "seen", true);
    let (within, unread) = (Arc::downgrade(&w), Arc::new(std::sync::Mutex::new(None)));
    let marked = unread.clone();
    w.server.between(Some(Arc::new(move || {
        if let Some(w) = within.upgrade().filter(|w| w.command(1).is_some_and(|read| !read.begun)) {
            *marked.lock().unwrap() = Some(w.mark("INBOX 1", "seen", false));
        }
    })));
    assert_eq!(w.tries(&read), Outcome::Cancelled);
    w.server.between(None);
    assert!(w.server.heard().iter().all(|said| !said.contains("INBOX")), "nothing is asked of its folder");
    let unread = unread.lock().unwrap().take().unwrap();
    assert!(!unread.claimed.as_ref().unwrap().begun, "and the newer knows that nothing reached the server");
    assert_eq!(w.tries(&unread), Outcome::Applied);
    assert_eq!((there(&w, "INBOX 1").2, w.row(ADA, "INBOX 1").seen), (vec![], false));
}

/// Whichever of the two is tried first: a mark is of its message, wherever that is as it goes.
#[test]
fn a_mark_follows_its_message_out_and_back() {
    for offers in WAYS {
        let w = holding(offers, &[A, A, B]);
        let (starred, archived) = (w.mark("INBOX 1", "flagged", true), w.file("archive", "INBOX 1", "g"));
        assert_eq!((w.tries(&archived), w.tries(&starred)), (Outcome::Applied, Outcome::Applied));
        assert_eq!(is_starred(&w, "INBOX 1"), (true, true), "{offers:?}: starred where it went");
        assert_eq!(is_starred(&w, "INBOX 2"), (false, false), "{offers:?}: and its other copy left alone");
        // Taken off as it is undone, before that star's try.
        let unstarred = w.mark("INBOX 1", "flagged", false);
        assert_eq!(reversed(&w.undone("g")), 1);
        assert_eq!(w.tries(&unstarred), Outcome::Applied);
        w.reconcile(ADA, "INBOX");
        assert_eq!((folder_of(&w, "INBOX 1").as_str(), is_starred(&w, "INBOX 1")), ("INBOX", (false, false)));
    }
}

/// Until it is known where a move left its message, a mark of it isn't asked where the message may no longer be.
#[test]
fn a_mark_waits_for_a_move_whose_end_isnt_known() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    w.tries(&w.file("archive", "INBOX 1", "g"));
    let starred = w.marks(w.row(ADA, "INBOX 1").pk, "flagged", true).unwrap();
    assert_eq!(w.tries(&starred), Outcome::Queued);
    let kick = w.commands.kicked();
    kick.wait(Duration::ZERO);
    w.later(61);
    w.passes();
    assert!(kick.wait(Duration::ZERO), "the move's end wakes the worker for it");
    w.passes();
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), is_starred(&w, "INBOX 1")), ("Archive", (true, true)));
}

/// The worker has it at once, not at its next poll.
#[test]
fn what_waited_for_a_move_goes_as_soon_as_that_is_taken_back() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Queued);
    let starred = w.mark("INBOX 1", "flagged", true);
    assert_eq!(w.tries(&starred), Outcome::Queued, "no one knows where its message is");
    let stop = Stop::default();
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&*w.commands, &stop));
        // Its first look has found nothing to do.
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(reversed(&w.undone("g")), 1);
        let began = Instant::now();
        let state = || w.command(number(&starred)).unwrap().state;
        while state() != "done" && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let went = state();
        stop.stop();
        assert_eq!(went, "done");
    });
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), is_starred(&w, "INBOX 1")), ("INBOX", (true, true)));
}

/// Another client filed the message meanwhile: the star met nothing where it was, so nothing here shows it.
#[test]
fn a_mark_whose_message_has_left_shows_on_no_copy_elsewhere() {
    let w = holding(&["MOVE", "UIDPLUS", "CONDSTORE"], &[A, B]);
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.mark("INBOX 1", "flagged", true)), Outcome::Queued);
    another_client_moves(&w, "INBOX", 1, "Archive");
    w.sync(ADA, &["Archive"]);
    w.reconcile(ADA, "INBOX");
    w.passes();
    assert_eq!(is_starred(&w, "INBOX 1"), (false, false));
}

#[test]
fn a_mark_given_up_on_is_asked_again_where_its_message_is_now() {
    let w = holding(&["MOVE", "UIDPLUS", "CONDSTORE"], &[A, B]);
    w.server.meets(ADA, "STORE", Trouble::No);
    let starred = w.mark("INBOX 1", "flagged", true);
    assert_eq!(w.tries(&starred), Outcome::Refused);
    w.tries(&w.file("archive", "INBOX 1", "g"));
    assert_eq!(w.commands.retry(number(&starred)), Ok(true));
    w.passes();
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), is_starred(&w, "INBOX 1")), ("Archive", (true, true)));
}

/// It was given back as it was given up on: dropped from the tray later, it changes nothing the person marked since.
#[test]
fn dropping_a_mark_given_up_on_leaves_what_was_marked_since() {
    let w = holding(&["MOVE", "UIDPLUS", "CONDSTORE"], &[A, B]);
    w.server.meets(ADA, "STORE", Trouble::No);
    let refused = w.mark("INBOX 1", "seen", true);
    assert_eq!((w.tries(&refused), w.row(ADA, "INBOX 1").seen), (Outcome::Refused, false));
    // Read on another client, and here with the next sync.
    another_client_flags(&w, "INBOX", 1, "\\Seen");
    w.sync(ADA, &["INBOX"]);
    w.server.heard();
    assert!(w.discards(ADA, number(&refused)).unwrap().is_some());
    assert_eq!((w.row(ADA, "INBOX 1").seen, w.server.heard()), (true, vec![]), "nor is its server asked anything");
    // Asked again, a mark takes the place of the one given up on, which the tray has no more of.
    w.server.meets(ADA, "STORE", Trouble::No);
    w.tries(&w.mark("INBOX 1", "flagged", true));
    assert_eq!(w.tries(&w.mark("INBOX 1", "flagged", true)), Outcome::Applied);
    assert!(w.queue().iter().all(|(_, _, state)| state == "done"), "{:?}", w.queue());
}

/// One given up on is over: what a newer mark replaces, and a refusal of that puts back, is what stands now.
#[test]
fn a_mark_refused_puts_back_what_stood_as_it_was_asked() {
    let w = holding(&["MOVE", "UIDPLUS", "CONDSTORE"], &[A, B]);
    w.server.meets(ADA, "STORE", Trouble::No);
    assert_eq!(w.tries(&w.mark("INBOX 1", "flagged", true)), Outcome::Refused);
    another_client_flags(&w, "INBOX", 1, "\\Flagged");
    w.sync(ADA, &["INBOX"]);
    w.server.meets(ADA, "STORE", Trouble::No);
    assert_eq!(w.tries(&w.mark("INBOX 1", "flagged", false)), Outcome::Refused);
    assert_eq!(is_starred(&w, "INBOX 1"), (true, true));
}

/// Its answer lost, a star may be on its server: dropped from the tray, it comes off there too.
#[test]
fn dropping_a_mark_that_may_have_landed_takes_it_off_its_server() {
    let w = holding(&["MOVE", "UIDPLUS", "CONDSTORE"], &[A, B]);
    w.server.meets(ADA, "STORE", Trouble::DoneUnheard);
    let starred = w.mark("INBOX 1", "flagged", true);
    assert_eq!(w.tries(&starred), Outcome::Queued);
    assert!(w.discards(ADA, number(&starred)).is_err(), "its server may be at it still");
    w.later(61);
    assert!(w.discards(ADA, number(&starred)).unwrap().is_some());
    w.sync(ADA, &["INBOX"]);
    assert_eq!((is_starred(&w, "INBOX 1"), w.queue()), ((false, false), vec![]));
}

// ── one change's trouble is its own ──

/// A star its server drops the connection at, every time: the message is archived all the same, at once.
#[test]
fn a_change_that_keeps_failing_holds_back_no_other_of_its_message() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    for _ in 0..3 {
        w.server.meets(ADA, "STORE", Trouble::Lost);
    }
    let starred = w.mark("INBOX 1", "flagged", true);
    assert_eq!(w.tries(&starred), Outcome::Queued);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
    w.passes();
    w.later(20);
    w.passes();
    assert_eq!(w.command(number(&starred)).unwrap().attempts, 2, "and only its own tries are counted");
    w.later(40);
    w.passes();
    assert_eq!((folder_of(&w, "INBOX 1").as_str(), is_starred(&w, "INBOX 1")), ("Archive", (true, true)));
}

/// The worker waits on Ada's server, which says nothing, as Bea's change is queued.
#[test]
fn one_accounts_silent_server_holds_up_no_other_accounts_changes() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.holds(BEA, "INBOX", &["<bea@example.test>"]);
    w.sync(BEA, &["INBOX"]);
    let read = |account: &str| w.commands.queue_flags(&[(w.row(account, "INBOX 1").pk, vec![("seen", true)])]).unwrap();
    w.server.silence(ADA, true);
    read(ADA);
    let stop = Stop::default();
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&*w.commands, &stop));
        w.server.a_login_waits();
        read(BEA);
        w.commands.kick();
        let began = Instant::now();
        while w.command(2).unwrap().state != "done" && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let went = w.command(2).unwrap().state;
        stop.stop();
        w.server.silence(ADA, false);
        assert_eq!(went, "done");
    });
    assert_eq!(w.command(1).unwrap().state, "queued");
}

#[test]
fn a_try_that_panics_is_an_attempt_that_failed_and_the_rest_of_the_pass_goes_on() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    let pks = [w.row(ADA, "INBOX 1").pk, w.row(ADA, "INBOX 2").pk];
    w.commands.queue_flags(&[(pks[0], vec![("seen", true)]), (pks[1], vec![("seen", true)])]).unwrap();
    w.server.meets(ADA, "STORE", Trouble::Panics);
    w.passes();
    let panicked = w.command(1).unwrap();
    assert_eq!((panicked.state.as_str(), panicked.attempts, panicked.next_attempt_at), ("queued", 1, NOW + 20));
    assert_eq!((panicked.last_error.as_deref(), w.command(2).unwrap().state.as_str()), (Some("Panic"), "done"));
    w.passes();
    assert_eq!(w.command(1).unwrap().attempts, 1, "it backs off as a lost connection does");
    assert_eq!((w.commands.release(BEA), w.commands.release(ADA)), (Ok(0), Ok(1)), "until its server answers again");
    w.passes();
    assert_eq!(w.command(1).unwrap().state, "done");
}

/// A click that waits for its try gets no answer, and its hidden message doesn't wait for a restart.
#[test]
fn a_click_whose_try_panics_leaves_the_change_to_the_worker_at_once() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::Panics);
    assert_eq!(w.commands.submit(&w.file("trash", "INBOX 1", "g")), Err(PANIC));
    let left = w.command(1).unwrap();
    assert_eq!((left.state.as_str(), left.next_attempt_at, left.attempts), ("queued", 0, 0));
    assert_eq!(w.row(ADA, "INBOX 1").hidden, Some(1));
    w.passes();
    assert_eq!(folder_of(&w, "INBOX 1"), "Trash");
}

/// The event of the change `id` given back, and what a client says of it.
fn given_back(id: i64, said: Option<(&str, &str)>) -> MailboxEvent {
    let given_back = said.map(|(kind, why)| GivenBack { kind: kind.to_owned(), why: why.to_owned() });
    MailboxEvent::Restored { id, account: ADA.to_owned(), given_back }
}

/// The event of an undo group with nothing left to take back.
fn undo_gone(group: &str) -> MailboxEvent {
    MailboxEvent::Page { topic: Topic::UndoGone, data: json!({"group": group}) }
}

/// Given up on, by the worker as by a try after the answer: its message is listed again, the clients are told why, the
/// tray holds it, and there is nothing to undo, which they are told too.
#[test]
fn a_change_given_up_on_is_given_back_told_and_nothing_to_undo() {
    for by in ["its try", "the worker", "the last attempt"] {
        let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
        let trashed = w.file("trash", "INBOX 1", "g");
        let why = if by == "the last attempt" { "ConnectionLost" } else { "refused" };
        if by != "its try" {
            w.commands.leave_to_worker(&[&trashed]).unwrap();
        }
        w.said();
        if by == "the last attempt" {
            for _ in 0..MailCommands::MAX_ATTEMPTS {
                w.server.meets(ADA, "LOGIN", Trouble::Lost);
                w.passes();
                w.later(900);
            }
        } else {
            // A MOVE refused goes by copy.
            w.server.meets(ADA, "MOVE", Trouble::No);
            w.server.meets(ADA, "COPY", Trouble::No);
            if by == "its try" { assert_eq!(w.tries(&trashed), Outcome::Refused) } else { w.passes() }
        }
        assert_eq!(w.row(ADA, "INBOX 1").hidden, None, "{by}");
        let told = vec![given_back(1, Some(("trash", why))), undo_gone("g")];
        assert_eq!((w.command(1).unwrap().state.as_str(), w.said()), ("error", told), "{by}");
        assert!(matches!(w.undone("g"), Err(Failure::Problem(problem)) if problem.kind == Kind::NotFound), "{by}");
    }
}

/// Several filed as one: the clients hear their Undo has nothing left once that is so, whatever took the last of them.
#[test]
fn an_undo_group_is_told_gone_as_its_last_change_goes() {
    for by in ["a refusal", "a discard", "an undo"] {
        let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
        let (first, second) = (w.file("trash", "INBOX 1", "g"), w.file("trash", "INBOX 2", "g"));
        let refused = |filed: &Accepted| {
            w.server.meets(ADA, "MOVE", Trouble::No);
            w.server.meets(ADA, "COPY", Trouble::No);
            assert_eq!(w.tries(filed), Outcome::Refused);
        };
        let gone = |said: Vec<MailboxEvent>| said.into_iter().filter(|event| *event == undo_gone("g")).count();
        refused(&first);
        assert_eq!(gone(w.said()), 0, "{by}: the other is still to take back");
        match by {
            "a refusal" => refused(&second),
            "a discard" => drop(w.discards(ADA, number(&second)).unwrap()),
            _ => assert_eq!(reversed(&w.undone("g")), 1),
        }
        assert_eq!(gone(w.said()), 1, "{by}");
    }
}

/// A message opened is marked read by itself, and nobody asked: where its server won't have it, it is unread again,
/// with nothing said but that mail changed, and nothing for the tray.
#[test]
fn a_mark_nobody_asked_for_is_given_back_with_nothing_said() {
    for by in ["its try", "the worker"] {
        let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
        let opened = w.marks_by(By::Itself, w.row(ADA, "INBOX 1").pk, "seen", true).unwrap();
        assert!(w.row(ADA, "INBOX 1").seen);
        w.said();
        w.server.meets(ADA, "STORE", Trouble::No);
        if by == "its try" {
            assert_eq!(w.tries(&opened), Outcome::Refused);
        } else {
            w.commands.leave_to_worker(&[&opened]).unwrap();
            w.passes();
        }
        assert_eq!((w.row(ADA, "INBOX 1").seen, w.queue()), (false, vec![]), "{by}");
        assert_eq!(w.said(), [given_back(1, None)], "{by}");
    }
}

/// Asked again by a Retry its message leaves the lists again, and filed again instead, the tray has one change of it.
#[test]
fn a_move_given_up_on_and_asked_again_is_one_change() {
    for by in ["a Retry", "filing it again"] {
        let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
        w.server.meets(ADA, "MOVE", Trouble::No);
        w.server.meets(ADA, "COPY", Trouble::No);
        assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Refused);
        if by == "a Retry" {
            assert!(w.commands.retry(1).unwrap());
        } else {
            w.file("archive", "INBOX 1", "h");
        }
        let [(id, _, _)] = &w.queue()[..] else { panic!("{by}: {:?}", w.queue()) };
        assert_eq!(w.row(ADA, "INBOX 1").hidden, Some(*id), "{by}");
    }
}

/// Someone waits for it, or no Retry would find a folder: nothing is left of it but the words.
#[test]
fn a_change_whose_refusal_is_heard_leaves_nothing_behind() {
    let w = holding(&["MOVE", "UIDPLUS"], &[A, B]);
    w.server.meets(ADA, "MOVE", Trouble::No);
    w.server.meets(ADA, "COPY", Trouble::No);
    assert_eq!(w.commands.submit(&w.file("trash", "INBOX 1", "g")), Ok(Outcome::Refused));
    // The account has no Junk folder.
    assert_eq!(w.tries(&w.file("junk", "INBOX 2", "h")), Outcome::NoFolder);
    assert_eq!((w.queue(), w.read(|tx| tx.undo_rows()).len()), (vec![], 0));
    assert!(w.rows(ADA).iter().all(|row| row.hidden.is_none()));
}

/// Its account was removed since: a try after the answer waits behind what a person waits for on the gate, and leaves
/// the gate a moment to what they ask next.
#[test]
fn a_try_after_the_answer_lets_what_a_person_waits_for_go_first() {
    let w = World::new(&["MOVE", "UIDPLUS"]);
    w.server.holds(GONE, "INBOX", &[A, B]);
    w.sync(GONE, &["INBOX"]);
    w.gates.asked();
    let filed = |words: &str| w.files("archive", w.row(GONE, words).pk, None, words).unwrap();
    assert_eq!(w.commands.submit_after_answer(&filed("INBOX 1"), MailCommands::YIELD), Ok(Outcome::Removed));
    assert_eq!(w.gates.asked(), [(Priority::AfterUser, MailCommands::YIELD)]);
    assert_eq!(w.commands.submit(&filed("INBOX 2")), Ok(Outcome::Removed));
    assert_eq!(w.gates.asked(), [(Priority::Interactive, Duration::ZERO)], "someone waits on it");
}

#[test]
fn a_read_only_process_refuses_a_change_before_anything_is_written_and_tries_none() {
    let w = World::reading_only(&["MOVE", "UIDPLUS"]);
    w.server.holds(ADA, "INBOX", &[A, B]);
    w.sync(ADA, &["INBOX"]);
    w.server.heard();
    let pk = w.row(ADA, "INBOX 1").pk;
    let moves = |tx: &dyn Tx| w.commands.accept_move_within(tx, "archive", pk, None, None);
    assert_eq!(command_ports::write(&*w.database, moves).err(), Some(READ_ONLY));
    let marks = |tx: &dyn Tx| w.commands.accept_flags_within(tx, pk, &[("seen", true)], By::Request);
    let marked = command_ports::write(&*w.database, marks);
    assert_eq!(marked.err(), Some(READ_ONLY));
    assert_eq!(w.commands.queue_flags(&[(pk, vec![("seen", true)])]).err(), Some(READ_ONLY));
    assert_eq!(w.commands.queue_moves("archive", &[(1, "INBOX", "a")], None).err(), Some(READ_ONLY));
    assert_eq!(w.commands.retry(1).err(), Some(READ_ONLY), "nor does the tray's Retry ask again");
    // What a full run left waits for the next.
    let left = "INSERT INTO mail_commands(account, idempotency_key, kind, message_id, src_folder, params, created_at) \
                VALUES('ada@example.test', 'a', 'flag', '<a@example.test>', 'INBOX', '{}', '')";
    w.database.write(|c| c.execute_batch(left)).unwrap();
    assert_eq!(w.commands.release(ADA), Ok(0));
    w.passes();
    assert_eq!((w.queue(), w.server.heard()), (vec![(1, "flag".to_owned(), "queued".to_owned())], vec![]));
}
