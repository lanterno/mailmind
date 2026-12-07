//! A person's move is answered once it is accepted, against an IMAP server on loopback: nothing is asked of the server
//! before the answer, and its try comes after it (`Filing::try_accepted`), so the words and the Undo offer wait for no
//! server. A change accepted isn't `begun` until a try opens a session, so an Undo that comes first asks no server.
//! The try leaves the gate a moment first (`MailCommands::YIELD`), so the next message's body, asked as the answer
//! comes, is read before it.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::time::Instant;

use mm_mailbox::commands::MailCommands;
use stand_in::{ADA, World, note, with_pdf, world};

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

/// Where in all the server heard the first command of Ada's that `is` picks out.
fn heard_at(w: &World, is: impl Fn(&str) -> bool) -> Option<usize> {
    w.imap.held().heard.iter().position(|h| h.user == ADA && is(&h.command))
}

#[test]
fn a_body_asked_a_moment_after_the_answer_comes_back_before_the_moves_try() {
    // Each too large for the opening a sync reads to hold it whole, so each is fetched as it is opened.
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=2).map(|uid| (uid, with_pdf(uid, "The plans, attached.", 100))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    let (_, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 1), None, Some("m-1"), None).unwrap();
    let next = w.pk(ADA, "INBOX", 2);
    let (answered, told) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            answered.send(()).unwrap();
            w.app.filing.try_accepted(accepting);
        });
        // The answer has gone, and the person opens the next message a moment after.
        told.recv().unwrap();
        std::thread::sleep(MailCommands::YIELD / 6);
        let opened = w.app.reading.bodies.message_body(next, false).unwrap();
        assert!(opened["ok"].as_bool().unwrap(), "{opened}");
        assert_eq!(heard_at(&w, |c| c.starts_with("UID MOVE") || c.starts_with("UID COPY")), None, "the try held back");
    });
    let body = heard_at(&w, |c| c.starts_with("UID FETCH") && c.ends_with("BODY.PEEK[])")).unwrap();
    let moved = heard_at(&w, |c| c.starts_with("UID MOVE") || c.starts_with("UID COPY")).unwrap();
    assert!(body < moved, "the body came back first, then the move was tried");
    assert_eq!(w.imap.ids_in(ADA, "Archive"), ["<plans-1@example.test>"]);
}

#[test]
fn rows_filed_together_yield_once_before_their_first_try_and_none_after() {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=5).map(|uid| (uid, note(uid))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    let key = |uid: u32| -> i64 {
        stand_in::database(w.home.path())
            .read(|c| {
                c.query_row(
                    "SELECT message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=?",
                    (ADA, uid),
                    |r| r.get(0),
                )
            })
            .unwrap()
    };
    let rows: Vec<_> = (1..=5).map(|uid| ((key(uid), "INBOX".to_owned(), Some(i64::from(uid))), false)).collect();
    let (said, accepting) = w.app.filing.file_many("archive", &rows, None, None).unwrap();
    assert_eq!(said["count"], 5);
    let started = Instant::now();
    w.app.filing.try_accepted(accepting);
    let took = started.elapsed();
    assert_eq!(w.imap.ids_in(ADA, "Archive").len(), 5);
    assert!(took >= MailCommands::YIELD, "the first try yielded: {took:?}");
    assert!(took < MailCommands::YIELD * 5, "the rest went straight after it: {took:?}");
}
