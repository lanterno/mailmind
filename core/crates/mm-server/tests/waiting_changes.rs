//! Changes a person makes while their server is away go as soon as it is back, against an IMAP server on loopback:
//! a sync that works after one that failed, a wake between them or not, and a person's Try again each let go of the
//! waits the changes were backing off, rather than leave them for minutes more. One given up on, asked again from the
//! tray, wakes the worker too, and is for the copy it was asked on where its folder holds the message twice.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::time::Duration;

use mm_mailbox::workers::Queue as _;
use stand_in::{ADA, World, note, world};

/// Ada's Inbox of two notes and her Archive, synced, then the server gone, and a note archived meanwhile, tried by the
/// worker and backing off.
fn archived_while_away() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=2).map(|uid| (uid, note(uid))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w.imap.away(true);
    let (filed, accepting) = w.app.filing.file_rows("archive", &[w.row(ADA, "INBOX", 1)], "g").unwrap();
    assert_eq!(filed.taken.len(), 1);
    // Its try, after the answer, finds no server, and leaves it to the worker.
    w.app.filing.try_accepted(accepting);
    w.app.commands.drain().unwrap();
    assert!(archived(&w).is_empty());
    w
}

fn archived(w: &World) -> Vec<String> {
    w.imap.ids_in(ADA, "Archive")
}

/// The server is back, and the worker passes by at once: the change still waits out its back-off.
fn back_but_still_waiting(w: &World) {
    w.imap.away(false);
    w.app.commands.drain().unwrap();
    assert!(archived(w).is_empty(), "it waits out its back-off, with nothing to say the server is back");
}

#[test]
fn a_sync_that_works_once_the_server_is_back_sends_what_waited_at_once() {
    let w = archived_while_away();
    w.app.syncing.sync_once();
    back_but_still_waiting(&w);
    w.app.syncing.sync_once();
    w.app.commands.drain().unwrap();
    assert_eq!(archived(&w), ["<note-1@example.test>"], "no minutes on: the clock hasn't moved");
}

#[test]
fn try_again_sends_what_waited_with_the_sync_it_sets_going() {
    let w = archived_while_away();
    back_but_still_waiting(&w);
    // No sync has failed in this process, as after a restart: the banner speaks from the record.
    assert_eq!(w.app.syncing.retry(Some(ADA)).unwrap(), ADA);
    w.app.commands.drain().unwrap();
    assert_eq!(archived(&w), ["<note-1@example.test>"]);
}

#[test]
fn a_wake_between_the_sync_that_failed_and_the_one_that_works_still_sends_what_waited() {
    let w = archived_while_away();
    w.app.syncing.sync_once();
    w.app.syncing.woke();
    back_but_still_waiting(&w);
    w.app.syncing.sync_once();
    w.app.commands.drain().unwrap();
    assert_eq!(archived(&w), ["<note-1@example.test>"]);
}

#[test]
fn a_change_given_up_on_and_asked_again_wakes_the_worker_which_sends_it() {
    let w = archived_while_away();
    let id: i64 = stand_in::database(w.home.path())
        .write(|tx| {
            tx.execute("UPDATE mail_commands SET state='error'", [])?;
            tx.query_row("SELECT id FROM mail_commands", [], |r| r.get(0))
        })
        .unwrap();
    w.imap.away(false);
    let worker = w.app.commands.kicked();
    worker.wait(Duration::ZERO);
    w.app.filing.pending_retry(id).unwrap();
    assert!(worker.wait(Duration::ZERO), "the worker would sleep on, for up to half a minute");
    w.app.commands.drain().unwrap();
    assert_eq!(archived(&w), ["<note-1@example.test>"]);
}

/// Ada's Inbox holding one message twice, and her Archive, synced.
fn one_message_twice() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1)), (2, note(1))]);
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w
}

/// Ada's Inbox as it is listed, newest first: each copy's UID, and whether it is starred.
fn inbox(w: &World) -> Vec<(i64, bool)> {
    let opened = w.opened(ADA, "INBOX");
    opened.batch.ranges.iter().flat_map(|range| &range.rows).map(|row| (row.uid, row.flagged)).collect()
}

/// The one change its server refused, asked again.
fn asked_again(w: &World) {
    let tray = w.app.commands.list_open(5).unwrap();
    assert_eq!(tray["stuck"], 1, "{tray}");
    w.app.filing.pending_retry(tray["items"][0]["id"].as_i64().unwrap()).unwrap();
}

#[test]
fn a_move_asked_again_takes_the_copy_it_was_asked_on_where_its_folder_holds_two() {
    let w = one_message_twice();
    w.imap.held().selects_refused = 1;
    let (_, accepting) = w.app.filing.file_rows("archive", &[w.row(ADA, "INBOX", 1)], "g").unwrap();
    assert_eq!(inbox(&w), [(2, false)]);
    w.app.filing.try_accepted(accepting);
    assert_eq!(inbox(&w), [(2, false), (1, false)], "refused, it is listed again");
    asked_again(&w);
    assert_eq!(inbox(&w), [(2, false)], "the copy that goes is the one hidden");
    w.app.commands.drain().unwrap();
    assert_eq!((archived(&w).len(), inbox(&w)), (1, vec![(2, false)]));
}

#[test]
fn a_star_asked_again_shows_on_the_copy_it_was_asked_on_where_its_folder_holds_two() {
    let w = one_message_twice();
    w.imap.held().selects_refused = 1;
    let (_, accepting) = w.app.filing.flag_rows("flagged", true, &[w.row(ADA, "INBOX", 1)]).unwrap();
    assert_eq!(inbox(&w), [(2, false), (1, true)]);
    w.app.filing.try_accepted(accepting);
    assert_eq!(inbox(&w), [(2, false), (1, false)], "refused, it is as it was");
    asked_again(&w);
    assert_eq!(inbox(&w), [(2, false), (1, true)]);
    w.app.commands.drain().unwrap();
    assert_eq!(inbox(&w), [(2, false), (1, true)]);
}
