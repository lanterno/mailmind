//! The change queue where a server numbers a folder's mail afresh, as Proton Bridge does when it is set up again
//! (`queue_world`): a UID from before names another message, or none, and only the Inbox is synced unasked. What was
//! asked of a message is still asked of it, and its row is its own.

#![allow(clippy::unwrap_used)]

mod queue_world;

use std::sync::{Arc, Mutex};

use mm_mailbox::command::Outcome;
use queue_world::{ADA, Doing, FOLDERS, Trouble, World, holding, number};

const A: &str = "<a@example.test>";
const B: &str = "<b@example.test>";
const BOTH: &[&str] = &["MOVE", "UIDPLUS"];

/// The words of what `folder` holds on its server.
fn holds(w: &World, folder: &str) -> Vec<String> {
    w.server.all(ADA).into_iter().filter(|(f, ..)| f == folder).map(|(_, _, words, _)| words).collect()
}

/// Archive was numbered afresh since it was last read here, so what is archived lands at a UID that another message's
/// row still has: taken back, that row doesn't follow it to the Inbox.
#[test]
fn an_undo_brings_back_no_other_messages_row() {
    let w = holding(BOTH, &[A, B]);
    let others = ["<1@example.test>", "<2@example.test>", "<3@example.test>", "<4@example.test>"];
    w.server.holds(ADA, "Archive", &others);
    w.sync(ADA, &["Archive"]);
    for uid in [2, 3, 4] {
        let (account, from, to) = (ADA.to_owned(), "Archive".to_owned(), "Clients".to_owned());
        w.server.another_client(&Doing::Move { account, from, uids: vec![uid], to });
    }
    w.server.renumber(ADA, "Archive", &[]);
    let archive = w.stored(ADA, "Archive");
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
    assert!(w.undone("g").is_ok());
    let inbox = [(2, "INBOX 2".to_owned(), B.to_owned()), (3, "INBOX 1".to_owned(), A.to_owned())];
    assert_eq!(w.stored(ADA, "INBOX"), inbox, "each by its own Message-ID");
    assert_eq!(w.stored(ADA, "Archive"), archive);
    w.sync(ADA, &FOLDERS);
    assert_eq!(w.stored(ADA, "INBOX"), inbox);
}

/// The same, numbered afresh between the filing and its Undo. A mark still on its way to the filed copy comes too.
#[test]
fn an_undo_finds_its_message_in_a_folder_numbered_afresh_since() {
    let w = holding(BOTH, &[A, B]);
    w.server.holds(ADA, "Archive", &["<1@example.test>", "<2@example.test>"]);
    w.sync(ADA, &["Archive"]);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
    let starred = w.marks(w.row(ADA, "INBOX 1").pk, "flagged", true).unwrap();
    w.server.renumber(ADA, "Archive", &["INBOX 1"]);
    assert!(w.undone("g").is_ok());
    assert_eq!(w.stored(ADA, "INBOX")[1], (3, "INBOX 1".to_owned(), A.to_owned()));
    assert_eq!(w.tries(&starred), Outcome::Applied);
    assert_eq!(w.server.at(ADA, "INBOX 1"), [("INBOX".to_owned(), 3, vec!["\\Flagged".to_owned()])]);
}

/// A move whose try was cut short leaves its message in a folder that is then numbered afresh and read again: taken
/// back by an Undo or a Discard, it is listed where its server has it. Another mail of its Message-ID, where it was
/// going, stays there.
#[test]
fn a_move_that_never_happened_is_taken_back_where_its_message_is_now() {
    for undo in [true, false] {
        let w = holding(BOTH, &[A, B]);
        w.server.holds(ADA, "Archive", &[A]);
        w.sync(ADA, &["Archive"]);
        w.server.meets(ADA, "MOVE", Trouble::Lost);
        let archived = w.file("archive", "INBOX 1", "g");
        assert_eq!(w.tries(&archived), Outcome::Queued);
        w.server.renumber(ADA, "INBOX", &["INBOX 2", "INBOX 1"]);
        w.sync(ADA, &["INBOX"]);
        let back = if undo { w.undone("g").is_ok() } else { w.discards(ADA, number(&archived)).unwrap().is_some() };
        assert!(back, "undo {undo}");
        w.passes();
        w.sync(ADA, &FOLDERS);
        let row = w.row(ADA, "INBOX 1");
        assert_eq!((row.folder.as_str(), row.uid, row.hidden), ("INBOX", 2, None), "undo {undo}");
        assert_eq!(w.server.at(ADA, "INBOX 1")[0].1, 2);
        assert_eq!(holds(&w, "Archive"), ["Archive 1", "Archive 2"]);
    }
}

/// A folder that was never read here says nothing of how it numbered its mail as a message was filed there. What is
/// asked of that message once it is numbered afresh is asked of it, and of no other at its UID.
#[test]
fn what_is_filed_in_a_folder_never_read_here_is_known_by_its_message_id() {
    for opened in [false, true] {
        let w = World::new(BOTH);
        w.server.holds(ADA, "INBOX", &[A, B]);
        w.server.holds(ADA, "Archive", &["<1@example.test>", "<2@example.test>"]);
        w.server.holds(ADA, "Trash", &[]);
        w.sync(ADA, &["INBOX"]);
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
        w.server.renumber(ADA, "Archive", &["INBOX 1"]);
        if opened {
            w.sync(ADA, &["Archive"]);
            let ids: Vec<(String, String)> =
                w.stored(ADA, "Archive").into_iter().map(|(_, words, id)| (words, id)).collect();
            let held = [("INBOX 1", A), ("Archive 1", "<1@example.test>"), ("Archive 2", "<2@example.test>")];
            assert_eq!(ids, held.map(|(words, id)| (words.to_owned(), id.to_owned())), "each row is its own message's");
        }
        assert_eq!(w.tries(&w.file("trash", "INBOX 1", "h")), Outcome::Applied);
        assert_eq!(holds(&w, "Trash"), ["INBOX 1"], "opened {opened}");
    }
}

/// Filed in such a folder, a message is asked something more as its server is away. The folder is numbered afresh, and
/// opened before that has gone: it is of this message still, and shows on no other's row.
#[test]
fn what_waits_in_a_folder_numbered_afresh_before_it_was_read_is_of_its_message() {
    for asked in ["trash", "star", "retry"] {
        let w = World::new(BOTH);
        w.server.holds(ADA, "INBOX", &[A, B]);
        w.server.holds(ADA, "Archive", &["<1@example.test>", "<2@example.test>"]);
        w.server.holds(ADA, "Trash", &[]);
        w.sync(ADA, &["INBOX"]);
        assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
        let (verb, met) = if asked == "retry" { ("MOVE", Trouble::No) } else { ("LOGIN", Trouble::Lost) };
        w.server.meets(ADA, verb, met);
        w.server.meets(ADA, "COPY", Trouble::No);
        let waits = if asked == "star" { w.mark("INBOX 1", "flagged", true) } else { w.file("trash", "INBOX 1", "h") };
        w.tries(&waits);
        w.server.meets_nothing(ADA);
        w.server.renumber(ADA, "Archive", &["INBOX 1"]);
        w.sync(ADA, &["Archive"]);
        if asked == "retry" {
            assert_eq!(w.commands.retry(number(&waits)), Ok(true));
        }
        w.passes();
        w.sync(ADA, &["Archive"]);
        let rows: Vec<(String, String, bool)> = w
            .rows(ADA)
            .into_iter()
            .filter(|row| row.folder != "INBOX")
            .map(|r| (r.folder, r.words, r.flagged))
            .collect();
        let kept = |words: &str| ("Archive".to_owned(), words.to_owned(), false);
        let own = if asked == "star" { ("Archive", true) } else { ("Trash", false) };
        let mut wanted = vec![kept("Archive 1"), kept("Archive 2"), (own.0.to_owned(), "INBOX 1".to_owned(), own.1)];
        let mut rows = rows;
        rows.sort();
        wanted.sort();
        assert_eq!(rows, wanted, "{asked}");
        assert_eq!(w.server.at(ADA, "INBOX 1")[0].0, own.0, "{asked}");
    }
}

/// A message's mark and its move are asked apart, its folder numbered afresh and read between them: the mark goes where
/// the move takes it, whichever was first.
#[test]
fn a_mark_and_a_move_stay_of_one_message_though_its_folder_is_numbered_afresh_between_them() {
    for mark_first in [true, false] {
        let w = holding(BOTH, &[A, B]);
        w.server.meets(ADA, "LOGIN", Trouble::Lost);
        let asks = |first: bool| {
            if first == mark_first { w.mark("INBOX 1", "flagged", true) } else { w.file("archive", "INBOX 1", "g") }
        };
        assert_eq!(w.tries(&asks(true)), Outcome::Queued);
        w.server.renumber(ADA, "INBOX", &["INBOX 2", "INBOX 1"]);
        w.sync(ADA, &["INBOX"]);
        assert_eq!(w.row(ADA, "INBOX 1").flagged, mark_first, "listed again as it was marked");
        let second = asks(false);
        if mark_first {
            assert_eq!(w.tries(&second), Outcome::Applied);
        }
        w.passes();
        w.tries(&second);
        w.passes();
        let there = &w.server.at(ADA, "INBOX 1")[0];
        assert_eq!((there.0.as_str(), there.2.as_slice()), ("Archive", &["\\Flagged".to_owned()][..]), "{mark_first}");
    }
}

/// A move waits for its server as its folder is numbered afresh and read again, which lists its message again: filed
/// from there, it goes where it was last asked to.
#[test]
fn a_message_listed_again_as_its_move_waits_goes_where_it_was_last_asked() {
    let w = holding(BOTH, &[A, B]);
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Queued);
    let starred = w.marks(w.row(ADA, "INBOX 2").pk, "flagged", true).unwrap();
    w.server.renumber(ADA, "INBOX", &["INBOX 2", "INBOX 1"]);
    w.sync(ADA, &["INBOX"]);
    let kept = w.file("archive", "INBOX 1", "h");
    let plain = w.marks(w.row(ADA, "INBOX 2").pk, "flagged", false).unwrap();
    let asked: Vec<i64> = w.queue().into_iter().map(|(id, _, _)| id).collect();
    assert_eq!(asked, [number(&kept), number(&plain)], "in place of what was asked before");
    assert!(w.undone("g").is_err(), "nor is there anything of it to undo");
    w.passes();
    assert_eq!(
        (w.tries(&kept), w.tries(&starred), w.tries(&plain)),
        (Outcome::Applied, Outcome::Cancelled, Outcome::Applied)
    );
    assert_eq!(holds(&w, "Archive"), ["Archive 1", "INBOX 1"]);
    assert!(w.server.at(ADA, "INBOX 2")[0].2.is_empty(), "not starred, as last asked");
}

/// The same, once that move has landed and gone unheard: what takes its place knows its server may hold it, so its Undo
/// asks that, and doesn't take the message for one that never left.
#[test]
fn a_move_in_the_place_of_one_that_went_unheard_is_undone_at_the_server() {
    let w = holding(BOTH, &[A, B]);
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Queued);
    w.server.renumber(ADA, "INBOX", &["INBOX 2", "INBOX 1"]);
    w.sync(ADA, &["INBOX"]);
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    w.passes();
    assert_eq!(w.row(ADA, "INBOX 1").hidden, None, "listed still, as no one here has heard");
    w.file("trash", "INBOX 1", "h");
    assert!(w.undone("h").is_ok());
    assert_eq!(w.server.at(ADA, "INBOX 1")[0].0, "INBOX");
}

/// Listed again as its move waits, a message is filed elsewhere as that move is at its server: it goes on from where
/// the first leaves it.
#[test]
fn a_message_filed_again_as_its_move_is_at_the_server_goes_where_it_was_last_asked() {
    let w = Arc::new(holding(BOTH, &[A, B]));
    w.server.meets(ADA, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.file("trash", "INBOX 1", "g")), Outcome::Queued);
    w.server.renumber(ADA, "INBOX", &["INBOX 2", "INBOX 1"]);
    w.sync(ADA, &["INBOX"]);
    let (within, filed) = (Arc::downgrade(&w), Arc::new(Mutex::new(None)));
    let filing = filed.clone();
    w.server.between(Some(Arc::new(move || {
        if let Some(w) = within.upgrade().filter(|w| w.command(1).is_some_and(|first| first.begun)) {
            filing.lock().unwrap().get_or_insert_with(|| w.file("archive", "INBOX 1", "h"));
        }
    })));
    w.passes();
    w.server.between(None);
    let filed = filed.lock().unwrap().take().unwrap();
    let row = w.row(ADA, "INBOX 1");
    assert_eq!((row.folder.as_str(), row.hidden), ("Trash", Some(number(&filed))));
    assert_eq!((w.tries(&filed), w.server.at(ADA, "INBOX 1")[0].0.as_str()), (Outcome::Applied, "Archive"));
}
