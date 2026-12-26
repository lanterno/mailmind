//! Thousands of messages filed with one command, and taken back with one Undo (`queue_world`): they go many to a MOVE,
//! and whatever meets trouble goes alone, so each message keeps what one filed by itself is sure of. What the queue
//! does with them is in docs/writes-and-undo.md.

#![allow(clippy::unwrap_used)]

mod queue_world;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_kernel::errors::Kind;
use mm_kernel::events::Topic;
use mm_mailbox::command::{Accepted, Command, Outcome, TOGETHER};
use mm_mailbox::commands::Told;
use mm_mailbox::sync_ports::MailboxEvent;
use queue_world::{ADA, ALL_MAIL, Doing, GMAIL, PROTON, Trouble, World, number};

/// What a server that moves many at once offers.
const MANY: &[&str] = &["MOVE", "UIDPLUS"];

/// `account`'s Inbox with `n` messages, "INBOX 1" the first, and its other `folders` empty, all read in.
fn holding(offers: &[&'static str], account: &str, n: usize, folders: &[&str]) -> World {
    let w = World::new(offers);
    let mids: Vec<String> = (1..=n).map(|n| format!("<{n}@example.test>")).collect();
    w.server.holds(account, "INBOX", &mids.iter().map(String::as_str).collect::<Vec<_>>());
    folders.iter().for_each(|folder| w.server.holds(account, folder, &[]));
    w.sync(account, &[&["INBOX"], folders].concat());
    w.server.heard();
    w
}

/// Ada's.
fn adas(offers: &[&'static str], n: usize) -> World {
    holding(offers, ADA, n, &["Archive", "Trash", "Clients"])
}

/// Every message `account`'s `folder` lists, filed with one command under the group "g".
fn files_all(w: &World, account: &str, folder: &str, kind: &str) -> Vec<Accepted> {
    let pks: Vec<i64> = w.rows(account).iter().filter(|row| row.folder == folder).map(|row| row.pk).collect();
    w.files_each(kind, &pks, None, "g")
}

/// The same, left to the worker.
fn leaves_all(w: &World, account: &str, folder: &str, kind: &str) -> Vec<Accepted> {
    let filed = files_all(w, account, folder, kind);
    w.commands.leave_to_worker(&filed.iter().collect::<Vec<_>>()).unwrap();
    filed
}

/// How many messages `folder` holds on the server, once each, and how many it lists.
fn count(w: &World, account: &str, folder: &str) -> (usize, usize) {
    let mut there: Vec<String> =
        w.server.all(account).into_iter().filter(|(f, ..)| f == folder).map(|(_, _, words, _)| words).collect();
    let copies = there.len();
    there.sort();
    there.dedup();
    assert_eq!(there.len(), copies, "{folder} holds one of them twice");
    let rows = w.rows(account);
    let listed: Vec<_> = rows.iter().filter(|row| row.folder == folder && row.hidden.is_none()).collect();
    for row in &listed {
        let at = w.server.at(account, &row.words);
        assert!(at.iter().any(|(f, uid, _)| f == folder && i64::from(*uid) == row.uid), "{row:?} is at {at:?}");
    }
    (copies, listed.len())
}

/// How many of what was heard are `verb`s.
fn asked(heard: &[String], verb: &str) -> usize {
    heard.iter().filter(|said| said.starts_with(verb)).count()
}

fn states(w: &World) -> Vec<String> {
    let mut states: Vec<String> = w.queue().into_iter().map(|(_, _, state)| state).collect();
    states.dedup();
    states
}

/// Two and a half turns' worth: a MOVE for each turn, on a session of its own, a handful of exchanges each, and the
/// same on the way back, with what is read again on one session a turn.
#[test]
fn many_go_and_come_back_in_a_few_exchanges() {
    let n = TOGETHER * 5 / 2;
    let w = adas(MANY, n);
    leaves_all(&w, ADA, "INBOX", "archive");
    w.said();
    w.passes();
    let heard = w.server.heard();
    assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((0, 0), (n, n)));
    assert_eq!((asked(&heard, "MOVE"), asked(&heard, "LOGIN"), heard.len()), (3, 3, 12), "{heard:?}");
    let applied = w.said().into_iter().map(|event| match event {
        MailboxEvent::Applied { ids, .. } => ids.len(),
        other => panic!("{other:?}"),
    });
    assert_eq!(applied.collect::<Vec<_>>(), [TOGETHER, TOGETHER, TOGETHER / 2], "the clients hear once a turn");

    let undone = w.undone("g").unwrap();
    assert_eq!((undone.reversed, undone.failed), (n, 0));
    let heard = w.server.heard();
    assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((n, n), (0, 0)));
    assert_eq!((asked(&heard, "MOVE"), asked(&heard, "LOGIN"), heard.len()), (3, 6, 21), "{heard:?}");
    let told = w.said().into_iter().filter(|event| matches!(event, MailboxEvent::Page { topic: Topic::UndoDone, .. }));
    assert_eq!(told.count(), 3, "and as each turn is back");
    assert!(w.command(1).unwrap().param("undone").is_some());
}

/// Filed with a click: the first of them go at once, and what of a turn can't is tried alone after it.
#[test]
fn a_persons_try_takes_them_together() {
    let w = adas(MANY, 5);
    let filed = files_all(&w, ADA, "INBOX", "trash");
    let came_to = w.tries_together(&filed);
    assert!(came_to.len() == 5 && came_to.values().all(|came_to| *came_to == Outcome::Applied));
    assert_eq!((asked(&w.server.heard(), "MOVE"), count(&w, ADA, "Trash")), (1, (5, 5)));
}

/// A server with no MOVE, or that doesn't say where a message landed, is asked for each alone, and each is kept.
#[test]
fn where_the_server_cant_each_goes_alone() {
    for offers in [&["MOVE"][..], &["UIDPLUS"], &[]] {
        let w = adas(offers, 6);
        leaves_all(&w, ADA, "INBOX", "archive");
        w.passes();
        let heard = w.server.heard();
        assert!(!heard.iter().any(|said| said.starts_with("MOVE [1, ")), "{offers:?}");
        assert_eq!((count(&w, ADA, "Archive"), states(&w)), ((6, 6), vec!["done".to_owned()]), "{offers:?}");
        assert_eq!(w.undone("g").unwrap().reversed, 6, "{offers:?}");
        assert!((1..=6).all(|n| w.row(ADA, &format!("INBOX {n}")).folder == "INBOX"), "{offers:?}");
    }
}

/// A refusal gives back only its own message: the MOVE refused is asked for each alone, and one of those is refused
/// again.
#[test]
fn a_refused_move_of_many_costs_only_the_message_refused_by_itself() {
    let w = adas(MANY, 4);
    leaves_all(&w, ADA, "INBOX", "archive");
    // All of them, then the first alone, which its server won't copy either.
    w.server.meets(ADA, "MOVE", Trouble::No);
    w.server.meets(ADA, "MOVE", Trouble::No);
    w.server.meets(ADA, "COPY", Trouble::No);
    w.said();
    w.passes();
    assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((1, 1), (3, 3)));
    assert_eq!((w.command(1).unwrap().state.as_str(), w.command(2).unwrap().state.as_str()), ("error", "done"));
    let given_back = w.said().into_iter().filter(|event| matches!(event, MailboxEvent::Restored { .. })).count();
    assert_eq!(given_back, 1);

    // And on the way back: only the one refused by itself stays, to be undone again.
    w.server.meets(ADA, "MOVE", Trouble::No);
    w.server.meets(ADA, "MOVE", Trouble::No);
    w.server.meets(ADA, "COPY", Trouble::No);
    let undone = w.undone("g").unwrap();
    assert_eq!((undone.reversed, undone.failed), (2, 1));
    assert_eq!(w.undone("g").unwrap().reversed, 1);
    assert_eq!(count(&w, ADA, "INBOX"), (4, 4));
}

/// The answer lost, whatever the server did of it: no message is lost, moved twice or left hidden, and a silence is
/// waited out by all of them.
#[test]
fn a_move_of_many_whose_answer_is_lost_is_done_once() {
    for trouble in [Trouble::Lost, Trouble::DoneUnheard, Trouble::StillAt] {
        let w = adas(MANY, 5);
        leaves_all(&w, ADA, "INBOX", "archive");
        w.server.meets(ADA, "MOVE", trouble);
        w.passes();
        assert_eq!((count(&w, ADA, "Archive").1, states(&w)), (0, vec!["queued".to_owned()]), "{trouble:?}");
        assert_eq!(asked(&w.server.heard(), "MOVE"), 1, "{trouble:?}");
        w.later(30);
        w.passes();
        if trouble != Trouble::Lost {
            assert_eq!(asked(&w.server.heard(), "MOVE"), 0, "{trouble:?}: it may be at them still");
        }
        w.server.finish();
        w.later(61);
        w.passes();
        assert_eq!((count(&w, ADA, "Archive"), states(&w)), ((5, 5), vec!["done".to_owned()]), "{trouble:?}");
        assert_eq!(w.undone("g").unwrap().reversed, 5, "{trouble:?}");
        assert_eq!(count(&w, ADA, "INBOX"), (5, 5), "{trouble:?}");
    }
}

/// The same of the way back: what one Undo couldn't say is done, the next finds done.
#[test]
fn a_way_back_of_many_whose_answer_is_lost_is_done_once() {
    for trouble in [Trouble::Lost, Trouble::DoneUnheard, Trouble::StillAt] {
        let w = adas(MANY, 5);
        leaves_all(&w, ADA, "INBOX", "archive");
        w.passes();
        w.server.meets(ADA, "MOVE", trouble);
        let undone = w.undone("g");
        if trouble == Trouble::Lost {
            assert_eq!(undone.unwrap().reversed, 5, "each went back alone, on another connection");
        } else {
            assert!(undone.is_err(), "{trouble:?}: it can't say it is done");
            w.server.finish();
            w.later(61);
            assert_eq!(w.undone("g").unwrap().reversed, 5, "{trouble:?}");
        }
        assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((5, 5), (0, 0)), "{trouble:?}");
    }
}

/// One another client filed meanwhile, or marked \Deleted, isn't held to the rest, nor they to it.
#[test]
fn what_isnt_where_the_rest_are_goes_alone() {
    let w = adas(MANY, 5);
    let (account, from) = (ADA.to_owned(), "INBOX".to_owned());
    leaves_all(&w, ADA, "INBOX", "archive");
    w.server.another_client(&Doing::Move { account, from, uids: vec![2], to: "Clients".to_owned() });
    let (account, folder, flags) = (ADA.to_owned(), "INBOX".to_owned(), vec!["\\Deleted".to_owned()]);
    w.server.another_client(&Doing::Store { account, folder, uids: vec![4], add: true, flags });
    w.server.heard();
    w.passes();
    let heard = w.server.heard();
    assert!(heard.contains(&"MOVE [1, 3, 4, 5] from INBOX to Archive".to_owned()), "{heard:?}");
    assert_eq!((count(&w, ADA, "Archive"), w.server.at(ADA, "INBOX 2")[0].0.as_str()), ((4, 4), "Clients"));
    assert!(w.server.at(ADA, "INBOX 4")[0].2.is_empty(), "a copy flagged \\Deleted would go with the next expunge");

    // Taken on from the Archive since, one of them doesn't come back, and the rest do.
    let (account, from) = (ADA.to_owned(), "Archive".to_owned());
    w.server.another_client(&Doing::Move { account, from, uids: vec![3], to: "Clients".to_owned() });
    let undone = w.undone("g").unwrap();
    assert_eq!((undone.reversed, undone.failed, count(&w, ADA, "INBOX")), (3, 2, (3, 3)));
}

/// One of them is of another folder by the time they are tried, as an Undo took its message there: its UID names another
/// message where the rest are, so it goes alone, from where it is.
#[test]
fn one_that_is_of_another_folder_by_now_takes_no_other_message_with_it() {
    let w = adas(MANY, 3);
    w.server.arrives(ADA, "Clients", "<client@example.test>", "a client's");
    w.sync(ADA, &["Clients"]);
    let pks = [w.row(ADA, "INBOX 2").pk, w.row(ADA, "a client's").pk];
    let filed = w.files_each("archive", &pks, None, "g");
    let run: Vec<&Command> = filed.iter().map(|one| one.claimed.as_ref().unwrap()).collect();
    let came_to = w.commands.submit_together(&run, Told::Later, Duration::ZERO).unwrap();
    assert_eq!(
        came_to.into_iter().collect::<Vec<_>>(),
        [(number(&filed[0]), Outcome::Applied)],
        "the other goes alone"
    );
    assert_eq!((count(&w, ADA, "INBOX"), w.server.at(ADA, "a client's")[0].0.as_str()), ((2, 2), "Clients"));
    assert_eq!(w.tries(&filed[1]), Outcome::Applied);
    assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((2, 2), (2, 2)));
}

/// The folder numbered afresh since they were filed: no UID says which is which, so each is found by its Message-ID.
#[test]
fn many_in_a_folder_numbered_afresh_are_each_found_by_their_message_id() {
    let w = adas(MANY, 4);
    leaves_all(&w, ADA, "INBOX", "archive");
    w.server.renumber(ADA, "INBOX", &["INBOX 3", "INBOX 1"]);
    w.passes();
    assert_eq!((count(&w, ADA, "Archive"), states(&w)), ((4, 4), vec!["done".to_owned()]));
}

/// Pressed with a turn of them at the server and the rest still to go, an Undo takes back what landed, and the rest
/// never leaves.
#[test]
fn an_undo_that_catches_them_on_their_way_takes_back_what_landed_and_drops_the_rest() {
    let n = TOGETHER * 2 + 50;
    let w = Arc::new(adas(MANY, n));
    leaves_all(&w, ADA, "INBOX", "archive");
    let (commands, undoing) = (AtomicUsize::new(0), Arc::new(Mutex::new(None)));
    let (within, pressed) = (Arc::downgrade(&w), undoing.clone());
    w.server.between(Some(Arc::new(move || {
        // With the first turn's session open, the Undo comes to wait for the gate.
        if commands.fetch_add(1, Ordering::SeqCst) == 1
            && let Some(w) = within.upgrade()
        {
            *pressed.lock().unwrap() = Some(std::thread::spawn(move || w.undone("g")));
            std::thread::sleep(Duration::from_millis(100));
        }
    })));
    w.passes();
    let undone = undoing.lock().unwrap().take().unwrap().join().unwrap().unwrap();
    w.server.between(None);
    assert_eq!((undone.reversed, undone.failed), (n, 0));
    assert_eq!((count(&w, ADA, "INBOX"), count(&w, ADA, "Archive")), ((n, n), (0, 0)));
    assert!(w.rows(ADA).iter().all(|row| row.hidden.is_none()));
    let moved = w.server.heard().iter().filter(|said| said.contains("from INBOX")).count();
    assert!(moved < 3, "what hadn't gone never went: {moved}");
    w.passes();
    assert_eq!(count(&w, ADA, "INBOX"), (n, n));
}

/// An Undo before any of them has gone asks no server.
#[test]
fn an_undo_of_many_none_of_which_has_gone_asks_no_server() {
    let n = TOGETHER * 2 + 50;
    let w = adas(MANY, n);
    leaves_all(&w, ADA, "INBOX", "archive");
    assert_eq!(w.undone("g").unwrap().reversed, n);
    assert_eq!((w.server.heard(), w.queue(), count(&w, ADA, "INBOX")), (vec![], vec![], (n, n)));
}

/// A server that says nothing to one turn of an Undo is asked no other, and all that stayed is there to undo again.
#[test]
fn a_silence_in_one_turn_of_an_undo_leaves_the_rest_to_undo_again() {
    let n = TOGETHER * 2;
    let w = adas(MANY, n);
    leaves_all(&w, ADA, "INBOX", "archive");
    w.passes();
    w.server.heard();
    w.server.meets(ADA, "MOVE", Trouble::DoneUnheard);
    let silent = w.undone("g").unwrap_err();
    assert!(matches!(silent, mm_kernel::errors::Failure::Problem(problem) if problem.kind == Kind::Unreachable));
    assert_eq!(asked(&w.server.heard(), "MOVE"), 1);
    w.later(61);
    assert_eq!((w.undone("g").unwrap().reversed, count(&w, ADA, "INBOX")), (n, (n, n)));
}

/// Proton marks read what lands in Trash: what was unread comes back so, and what was read stays read.
#[test]
fn many_come_back_from_protons_trash_as_read_as_they_were() {
    let w = holding(MANY, PROTON, 4, &["Trash"]);
    let read = w.marks(w.row(PROTON, "INBOX 2").pk, "seen", true).unwrap();
    assert_eq!(w.tries(&read), Outcome::Applied);
    let filed = leaves_all(&w, PROTON, "INBOX", "trash");
    w.passes();
    assert!(w.server.all(PROTON).iter().all(|(_, _, _, flags)| flags == &["\\Seen"]), "as Proton has it");
    assert_eq!(w.command(number(&filed[0])).unwrap().outcome["unseen"], true);
    w.server.heard();
    assert_eq!(w.undone("g").unwrap().reversed, 4);
    let heard = w.server.heard();
    assert_eq!(asked(&heard, "STORE"), 1, "{heard:?}");
    let seen = |words: &str| (w.row(PROTON, words).seen, w.server.at(PROTON, words)[0].2 == ["\\Seen"]);
    assert_eq!(["INBOX 1", "INBOX 2", "INBOX 3"].map(seen), [(false, false), (true, true), (false, false)]);
}

/// Gmail's archive takes one label off them all, and its Undo puts it back; thrown away from under a label, each comes
/// back to the Inbox too where it was there.
#[test]
fn many_on_gmail_lose_a_label_together_and_get_it_back() {
    let w = World::new(&["MOVE", "UIDPLUS", "CONDSTORE"]);
    for folder in ["INBOX", "Travel", ALL_MAIL, "[Gmail]/Trash", "[Gmail]/Spam"] {
        w.server.holds(GMAIL, folder, &[]);
    }
    for (n, labels) in [(1, &["INBOX", "Travel"][..]), (2, &["INBOX", "Travel"]), (3, &["Travel"])] {
        for folder in labels.iter().chain(&[ALL_MAIL]) {
            w.server.arrives(GMAIL, folder, &format!("<{n}@example.test>"), &format!("message {n}"));
        }
    }
    let folders = ["INBOX", "Travel", ALL_MAIL, "[Gmail]/Trash"];
    w.sync(GMAIL, &folders);
    w.server.heard();
    leaves_all(&w, GMAIL, "INBOX", "archive");
    w.passes();
    let heard = w.server.heard();
    assert!(heard.contains(&"STORE [1, 2] -\\Inbox in INBOX".to_owned()), "{heard:?}");
    assert_eq!(
        (count(&w, GMAIL, "INBOX"), count(&w, GMAIL, ALL_MAIL), count(&w, GMAIL, "Travel")),
        ((0, 0), (3, 3), (3, 3))
    );
    assert_eq!(w.undone("g").unwrap().reversed, 2);
    let heard = w.server.heard();
    assert_eq!(asked(&heard, "STORE"), 1, "{heard:?}");
    assert_eq!((count(&w, GMAIL, "INBOX"), count(&w, GMAIL, ALL_MAIL)), ((2, 2), (3, 3)));

    leaves_all(&w, GMAIL, "Travel", "trash");
    w.passes();
    assert_eq!(
        (count(&w, GMAIL, "INBOX"), count(&w, GMAIL, "Travel"), count(&w, GMAIL, "[Gmail]/Trash")),
        ((0, 0), (0, 0), (3, 3))
    );
    assert_eq!(w.undone("g").unwrap().reversed, 3);
    w.sync(GMAIL, &folders);
    assert_eq!((count(&w, GMAIL, "INBOX"), count(&w, GMAIL, "Travel")), ((2, 2), (3, 3)));
}

/// Its try panics: each is an attempt that failed, and none is left hidden for good.
#[test]
fn a_panic_in_a_try_of_many_costs_each_an_attempt() {
    let w = adas(MANY, 3);
    leaves_all(&w, ADA, "INBOX", "archive");
    w.server.meets(ADA, "MOVE", Trouble::Panics);
    w.passes();
    let first = w.command(1).unwrap();
    assert_eq!(
        (states(&w), first.attempts, first.last_error.as_deref()),
        (vec!["queued".to_owned()], 1, Some("Panic"))
    );
    w.later(61);
    w.passes();
    assert_eq!((count(&w, ADA, "Archive"), states(&w)), ((3, 3), vec!["done".to_owned()]));
}
