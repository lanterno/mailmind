//! What a person's filing tells the open tabs, against an IMAP server on loopback: nothing as it is answered, then its
//! moves' tries, which land after that answer, told once, as `commands-changed`, however many messages it moved, since
//! no worker will tell of them; one the worker has is the tray's, and the worker tells of it once it lands.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use futures_core::Stream;
use mm_server::events::TabStream;
use stand_in::{ADA, World, note, world};

/// A reply to Note 1, in its conversation.
fn reply(uid: u32) -> Vec<u8> {
    format!(
        "From: Lin <lin@example.test>\r\nTo: Ada <{ADA}>\r\nSubject: Re: Note 1\r\n\
         Date: Mon, 02 Nov 2026 1{uid}:00:00 +0000\r\nMessage-ID: <reply-{uid}@example.test>\r\n\
         In-Reply-To: <note-1@example.test>\r\nReferences: <note-1@example.test>\r\n\r\nYes, {uid}.\r\n"
    )
    .into_bytes()
}

/// Ada's Inbox of Note 1 and two replies to it, and her Archive, synced.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1)), (2, reply(2)), (3, reply(3))]);
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w
}

/// The topics a tab heard since it opened, in order.
fn heard(tab: &mut TabStream) -> Vec<String> {
    let mut frames = String::new();
    while let Poll::Ready(Some(Ok(frame))) = Pin::new(&mut *tab).poll_next(&mut Context::from_waker(Waker::noop())) {
        frames.push_str(&frame);
    }
    frames.lines().filter_map(|l| l.strip_prefix("event: ")).filter(|t| *t != "hello").map(str::to_owned).collect()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
}

#[test]
fn a_conversation_filed_tells_the_open_tabs_once_its_tries_land() {
    let w = synced();
    let runtime = runtime();
    let _entered = runtime.enter();
    let mut tab = TabStream::new(w.app.events.listen(None).unwrap(), "b1");
    let (filed, accepting) = w.app.filing.file_rows("archive", &[w.whole(ADA, "INBOX", 1)], "g").unwrap();
    assert_eq!((filed.taken.len(), filed.queued), (3, 0));
    assert!(w.imap.ids_in(ADA, "Archive").is_empty(), "answered before any try");
    assert!(heard(&mut tab).is_empty());
    w.app.filing.try_accepted(accepting);
    assert_eq!(w.imap.ids_in(ADA, "Archive").len(), 3);
    assert_eq!(heard(&mut tab), ["commands-changed"]);
}

#[test]
fn a_message_filed_tells_the_open_tabs_once_its_try_lands() {
    let w = synced();
    let runtime = runtime();
    let _entered = runtime.enter();
    let mut tab = TabStream::new(w.app.events.listen(None).unwrap(), "b1");
    let (filed, accepting) = w.app.filing.file_rows("archive", &[w.row(ADA, "INBOX", 2)], "g").unwrap();
    assert_eq!((filed.taken.len(), filed.queued), (1, 0));
    assert!(heard(&mut tab).is_empty());
    w.app.filing.try_accepted(accepting);
    assert_eq!(heard(&mut tab), ["commands-changed"]);
}

#[test]
fn rows_filed_together_tell_the_open_tabs_once() {
    let w = synced();
    let runtime = runtime();
    let _entered = runtime.enter();
    let mut tab = TabStream::new(w.app.events.listen(None).unwrap(), "b1");
    let rows = [2, 3].map(|uid| w.row(ADA, "INBOX", uid));
    let (filed, accepting) = w.app.filing.file_rows("archive", &rows, "g").unwrap();
    assert_eq!((filed.taken.len(), filed.queued), (2, 0));
    w.app.filing.try_accepted(accepting);
    assert_eq!(heard(&mut tab), ["commands-changed"]);
}

#[test]
fn a_move_the_worker_has_is_the_trays_and_tells_of_no_landing() {
    let w = synced();
    let runtime = runtime();
    let _entered = runtime.enter();
    let mut tab = TabStream::new(w.app.events.listen(None).unwrap(), "b1");
    w.imap.away(true);
    let (filed, accepting) = w.app.filing.file_rows("archive", &[w.whole(ADA, "INBOX", 1)], "g").unwrap();
    assert_eq!((filed.taken.len(), filed.queued), (3, 0), "nothing was tried before the answer");
    w.app.filing.try_accepted(accepting);
    assert_eq!(w.app.commands.list_open(50).unwrap()["waiting"], 3);
    let topics = heard(&mut tab);
    assert_eq!(topics.iter().filter(|t| *t == "outbox").count(), 1, "once for them all: {topics:?}");
    assert!(!topics.iter().any(|t| t == "commands-changed"), "{topics:?}");
}
