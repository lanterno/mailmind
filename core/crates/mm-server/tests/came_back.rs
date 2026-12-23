//! Mail that comes back to a folder under the UID it had there, as Gmail gives it (`Ingest::came_back`): no search
//! above the folder's watermark names it, and a sync finds it among what changed. What else changed and isn't stored
//! here is left as it is.

#![allow(clippy::unwrap_used)]

mod queue_world;

use mm_mailbox::command::Outcome;
use mm_mailbox::sync_plan::CHUNK;
use queue_world::{ADA, ALL_MAIL, Doing, GMAIL, World};

const TRASH: &str = "[Gmail]/Trash";

/// The folders `words` is listed in here.
fn listed(w: &World, account: &str, words: &str) -> Vec<String> {
    let shown = w.shown(account, words).into_iter().filter(|row| row.hidden.is_none());
    shown.map(|row| row.folder).collect()
}

/// Thrown away in another client and put back there, a reconcile between them.
#[test]
fn a_message_put_back_in_another_client_is_listed_again() {
    let w = World::new(&["MOVE", "UIDPLUS", "CONDSTORE"]);
    let folders = ["INBOX", ALL_MAIL, TRASH];
    folders.iter().for_each(|folder| w.server.holds(GMAIL, folder, &[]));
    for (words, folder) in [("one", "INBOX"), ("one", ALL_MAIL), ("two", "INBOX"), ("two", ALL_MAIL)] {
        w.server.arrives(GMAIL, folder, &format!("<{words}@example.test>"), words);
    }
    w.sync(GMAIL, &folders);
    let moves = |from: &str, to: &str| {
        let at = w.server.at(GMAIL, "one").into_iter().find(|(folder, ..)| folder == from).unwrap().1;
        let (account, from, to) = (GMAIL.to_owned(), from.to_owned(), to.to_owned());
        w.server.another_client(&Doing::Move { account, from, uids: vec![at], to });
        w.sync(GMAIL, &folders);
    };
    moves("INBOX", TRASH);
    folders.iter().for_each(|folder| w.reconcile(GMAIL, folder));
    assert_eq!(listed(&w, GMAIL, "one"), [TRASH]);
    moves(TRASH, "INBOX");
    folders.iter().for_each(|folder| w.reconcile(GMAIL, folder));
    let mut back = listed(&w, GMAIL, "one");
    back.sort();
    assert_eq!(back, ["INBOX", ALL_MAIL]);
    assert_eq!(w.shown(GMAIL, "one").iter().map(|row| row.uid).max(), Some(1), "under the UID it had");
}

/// A server with neither MOVE nor UIDPLUS keeps the original of what was moved, flagged \Deleted.
#[test]
fn an_original_on_its_way_out_has_not_come_back() {
    let w = queue_world::holding(&["CONDSTORE"], &["<a@example.test>", "<b@example.test>"]);
    assert_eq!(w.tries(&w.file("archive", "INBOX 1", "g")), Outcome::Applied);
    assert_eq!(w.server.at(ADA, "INBOX 1").len(), 2);
    w.sync(ADA, &["INBOX", "Archive"]);
    assert_eq!(listed(&w, ADA, "INBOX 1"), ["Archive"]);
}

/// The older mail of a folder whose first scan is still going is the background's to read, though it changes meanwhile.
#[test]
fn older_mail_still_to_be_read_has_not_come_back() {
    let w = World::new(&["CONDSTORE"]);
    let ids: Vec<String> = (0..=CHUNK).map(|n| format!("<{n}@example.test>")).collect();
    w.server.holds(ADA, "Clients", &ids.iter().map(String::as_str).collect::<Vec<_>>());
    w.sync(ADA, &["Clients"]);
    let (account, folder, flags) = (ADA.to_owned(), "Clients".to_owned(), vec!["\\Flagged".to_owned()]);
    w.server.another_client(&Doing::Store { account, folder, uids: vec![1, 2], add: true, flags });
    w.sync(ADA, &["Clients"]);
    assert_eq!((listed(&w, ADA, "Clients 1"), w.row(ADA, "Clients 2").flagged), (Vec::new(), true));
}
