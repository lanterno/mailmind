//! A server with neither MOVE nor UIDPLUS, as an old one is, on loopback: a message moved there is copied, and its
//! original is flagged \Deleted and stays, since no command would remove it alone. What goes over the whole Inbox time
//! after time, a sweep and an expiry rule's rounds, takes each message to Trash once.

#![allow(clippy::unwrap_used)]

mod stand_in;

use serde_json::json;
use stand_in::{ADA, World, world};

/// A shop's newsletter.
fn letter(uid: u32) -> Vec<u8> {
    format!(
        "From: Shop <newsletter@shop.example.test>\r\nTo: Ada <{ADA}>\r\nSubject: Deal {uid}\r\n\
         Date: Mon, 02 Nov 2026 09:00:00 +0000\r\nMessage-ID: <deal-{uid}@example.test>\r\n\
         List-Unsubscribe: <mailto:out@shop.example.test>\r\n\r\nDeal {uid}.\r\n"
    )
    .into_bytes()
}

/// Ada's Inbox of three newsletters, read, and her Trash, synced.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=3).map(|uid| (uid, letter(uid))));
    imap.add(ADA, "Trash", []);
    for uid in 1..=3 {
        imap.held().flags.insert((ADA.to_owned(), "INBOX".to_owned(), uid), ["\\Seen".to_owned()].into());
    }
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w
}

/// How many messages Ada's Trash holds.
fn trashed(w: &World) -> usize {
    w.imap.ids_in(ADA, "Trash").len()
}

#[test]
fn a_sweep_takes_each_message_once_and_the_next_finds_none() {
    let w = synced();
    for moved in [3, 0] {
        let swept = w.app.cleanups.sweeps.run(Some(ADA), false).unwrap();
        assert_eq!((&swept["results"][0]["moved"], trashed(&w)), (&json!(moved), 3));
    }
    assert_eq!(w.app.undo.undo_last().unwrap().reversed, 3);
}

#[test]
fn an_expiry_rules_rounds_take_each_message_once() {
    let w = synced();
    w.app.cleanups.expiry.set(Some("newsletter@shop.example.test"), Some(1)).unwrap();
    w.clock.shift(30 * 86_400);
    for round in 1..=3 {
        w.app.cleanups.expiry.round().unwrap();
        assert_eq!(trashed(&w), 3, "after round {round}");
        w.clock.shift(3600);
    }
}
