//! A person's move is answered once it is accepted, against an IMAP server on loopback: nothing is asked of the server
//! before the answer, and its try comes after it (`Filing::try_accepted`), so the words and the Undo offer wait for no
//! server. A change accepted isn't `begun` until a try opens a session, so an Undo that comes first asks no server.

#![allow(clippy::unwrap_used)]

mod stand_in;

use stand_in::{ADA, World, note, world};

/// Ada's Inbox of two notes and her Archive, synced.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=2).map(|uid| (uid, note(uid))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w
}

/// Whether the change `id` may have reached its server, as the database keeps it.
fn begun(w: &World, id: i64) -> bool {
    stand_in::database(w.home.path())
        .read(|c| c.query_row("SELECT begun FROM mail_commands WHERE id=?", [id], |r| r.get(0)))
        .unwrap()
}

#[test]
fn a_move_is_answered_before_its_server_is_asked_and_its_try_lands_after() {
    let w = synced();
    let mark = w.imap.mark();
    let (said, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 1), None, Some("m-1"), None).unwrap();
    assert_eq!(
        (&said["msg"], &said["status"], &said["undoable"]),
        (&"archived".into(), &"accepted".into(), &true.into())
    );
    assert!(w.imap.since(mark, ADA).is_empty(), "nothing asked of the server before the answer");
    assert!(!begun(&w, 1), "no try has opened a session");
    w.app.filing.try_accepted(accepting);
    assert_eq!(w.imap.ids_in(ADA, "Archive"), ["<note-1@example.test>"]);
    assert_eq!(w.app.commands.list_open(50).unwrap()["waiting"], 0);
}

#[test]
fn an_undo_before_the_try_asks_no_server_and_the_try_then_moves_nothing() {
    let w = synced();
    let (_, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 2), None, Some("m-1"), None).unwrap();
    let mark = w.imap.mark();
    let undone = w.app.undo.undo_last().unwrap();
    assert_eq!(undone["ok"], true, "{undone}");
    assert!(w.imap.since(mark, ADA).is_empty(), "the change never began, so its Undo asked nothing");
    w.app.filing.try_accepted(accepting);
    assert!(w.imap.ids_in(ADA, "Archive").is_empty(), "its try found it taken back");
    assert_eq!(w.imap.ids_in(ADA, "INBOX").len(), 2);
}
