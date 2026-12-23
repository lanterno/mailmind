//! The contract's commands carried out (`mm_server::commands::run`), against an IMAP server on loopback: each answered
//! with what it came to, one Undo taking back all of it, by the group the answer names. A row standing for a
//! conversation takes what the command says of one: all it has in the row's folder, all of it anywhere, or the message
//! the row shows.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::collections::BTreeSet;
use std::time::Duration;

use mm_app::{Command, CommandDone, FilingVerb, MailFlag, RowName, SnoozePreset, SnoozeUntil, SnoozeWhen};
use mm_kernel::errors::{Failure, Kind};
use mm_server::commands::run;
use stand_in::{ADA, World, note, world};

#[test]
fn the_contracts_snooze_presets_are_the_use_cases() {
    assert_eq!(SnoozePreset::ALL.map(SnoozePreset::word), mm_attention::snoozing::PRESETS);
}

/// A reply to Note 1, in its conversation.
fn reply(uid: u32) -> Vec<u8> {
    format!(
        "From: Lin <lin@example.test>\r\nTo: Ada <{ADA}>\r\nSubject: Re: Note 1\r\n\
         Date: Mon, 02 Nov 2026 0{uid}:00:00 +0000\r\nMessage-ID: <reply-{uid}@example.test>\r\n\
         In-Reply-To: <note-1@example.test>\r\nReferences: <note-1@example.test>\r\n\r\nYes, {uid}.\r\n"
    )
    .into_bytes()
}

/// Ada's Inbox of a conversation, Note 1 and two replies to it, and Note 4 apart; a third reply filed in Clients; and
/// her Archive, all synced.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1)), (2, reply(2)), (3, reply(3)), (4, note(4))]);
    imap.add(ADA, "Clients", [(1, reply(5))]);
    imap.add(ADA, "Archive", []);
    imap.held().offers = vec!["UIDPLUS"];
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w.app.ingest.ingest_messages(ADA, "Clients", &["<reply-5@example.test>".to_owned()]).unwrap();
    w
}

/// `command` carried out, and its tries run.
fn done(w: &World, command: Command) -> CommandDone {
    let done = run(&w.app, command).unwrap();
    assert_eq!(w.app.work.settle(Duration::from_secs(10)), 0, "its tries are still running");
    done
}

fn undo(w: &World, done: &CommandDone) -> CommandDone {
    self::done(w, Command::Undo { group: done.undo_group.clone() })
}

fn unread(w: &World, folder: &str, ids: &[&str]) -> Vec<bool> {
    ids.iter().map(|id| !w.imap.flags_of(ADA, folder, &format!("<{id}@example.test>")).contains("\\Seen")).collect()
}

fn starred(w: &World, ids: &[&str]) -> BTreeSet<String> {
    let of = |id: &&&str| w.imap.flags_of(ADA, "INBOX", &format!("<{id}@example.test>")).contains("\\Flagged");
    ids.iter().filter(of).map(|id| (*id).to_owned()).collect()
}

const CONVERSATION: [&str; 3] = ["note-1", "reply-2", "reply-3"];

#[test]
fn one_undo_takes_back_everything_a_command_filed() {
    let w = synced();
    let rows = vec![w.whole(ADA, "INBOX", 3), w.row(ADA, "INBOX", 4)];
    let filed = done(&w, Command::File { verb: FilingVerb::Archive, rows });
    assert_eq!((filed.count, filed.failed, filed.rows_failed, filed.partial), (4, 0, 0, false));
    assert_eq!(filed.filed.len(), 4, "each copy that left, for the lists that hold them");
    assert_eq!(w.imap.ids_in(ADA, "Archive").len(), 4);
    assert_eq!(w.imap.ids_in(ADA, "Clients").len(), 1, "what the conversation has in another folder stays");
    let back = undo(&w, &filed);
    assert_eq!((back.count, back.failed, back.undone.as_deref()), (4, 0, Some("Archived")));
    assert_eq!(w.imap.ids_in(ADA, "INBOX").len(), 4);
}

#[test]
fn junk_takes_the_rows_message_and_never_its_conversation() {
    let w = synced();
    w.imap.add(ADA, "Junk", []);
    w.app.folders.invalidate(None).unwrap();
    let rows = vec![w.whole(ADA, "INBOX", 3)];
    assert_eq!(done(&w, Command::File { verb: FilingVerb::Junk, rows }).count, 1);
    assert_eq!(w.imap.ids_in(ADA, "INBOX").len(), 3);
}

#[test]
fn a_conversation_reads_as_asked_by_the_fewest_marks_that_make_it() {
    let w = synced();
    let whole = || vec![w.whole(ADA, "INBOX", 3)];
    let seen = |on, rows| Command::Flag { flag: MailFlag::Seen, on, rows };
    let star = |on, rows| Command::Flag { flag: MailFlag::Flagged, on, rows };
    assert_eq!(done(&w, seen(true, whole())).count, 3);
    assert_eq!(unread(&w, "INBOX", &CONVERSATION), [false, false, false]);
    assert_eq!(unread(&w, "Clients", &["reply-5"]), [true], "a mark stays in the row's folder, as filing does");
    let marked = done(&w, seen(false, whole()));
    assert_eq!(
        (marked.count, marked.undo_group),
        (1, None),
        "one unread message makes it unread, and a mark isn't undone"
    );
    assert_eq!(unread(&w, "INBOX", &CONVERSATION), [false, false, true]);
    assert_eq!(done(&w, star(true, whole())).count, 1);
    assert_eq!(starred(&w, &CONVERSATION), ["reply-3".to_owned()].into());
    done(&w, star(true, vec![w.row(ADA, "INBOX", 1)]));
    assert_eq!(done(&w, star(false, whole())).count, 2, "every star of it in the way comes off");
    assert!(starred(&w, &CONVERSATION).is_empty());
    assert_eq!(done(&w, star(false, whole())), CommandDone::default(), "it reads as asked already");
}

/// The row shows the latest message that isn't snoozed. A star on the hidden one would show on no row until it wakes.
#[test]
fn a_star_goes_on_the_message_its_row_shows_though_a_later_one_is_snoozed() {
    let w = synced();
    let later = SnoozeWhen::Preset(SnoozePreset::Tomorrow);
    done(&w, Command::Snooze { rows: vec![w.row(ADA, "INBOX", 3)], when: later });
    let row = w.whole(ADA, "INBOX", 2);
    done(&w, Command::Flag { flag: MailFlag::Flagged, on: true, rows: vec![row.clone()] });
    assert_eq!(starred(&w, &CONVERSATION), ["reply-2".to_owned()].into());
    // Its message gone, the row still names its conversation, whose latest there takes the mark.
    let gone = RowName { copy: mm_app::MessageCopy::new(99_999, "INBOX", 77), ..row };
    done(&w, Command::Flag { flag: MailFlag::Seen, on: true, rows: vec![gone.clone()] });
    done(&w, Command::Flag { flag: MailFlag::Seen, on: false, rows: vec![gone] });
    assert_eq!(unread(&w, "INBOX", &CONVERSATION).iter().filter(|unread| **unread).count(), 1);
}

#[test]
fn a_snooze_hides_a_conversation_in_every_folder_and_its_undo_brings_it_back() {
    let w = synced();
    let until = SnoozeWhen::Until(SnoozeUntil::Seconds(stand_in::NOW + 7200));
    let hidden = done(&w, Command::Snooze { rows: vec![w.whole(ADA, "INBOX", 3)], when: until });
    assert_eq!((hidden.count, hidden.until), (4, Some(stand_in::NOW + 7200)));
    let snoozed = || -> i64 {
        stand_in::database(w.home.path())
            .read(|c| c.query_row("SELECT COUNT(*) FROM snoozes", [], |r| r.get(0)))
            .unwrap()
    };
    assert_eq!(snoozed(), 4);
    assert_eq!(undo(&w, &hidden).undone.as_deref(), Some("Snoozed"));
    assert_eq!(snoozed(), 0);
    let past = SnoozeWhen::Until(SnoozeUntil::Seconds(stand_in::NOW - 1));
    let refused = run(&w.app, Command::Snooze { rows: vec![w.row(ADA, "INBOX", 4)], when: past });
    assert!(matches!(refused, Err(Failure::Problem(no)) if no.kind == Kind::Refused));
}

#[test]
fn conversations_muted_together_go_back_together() {
    let w = synced();
    let rows = vec![w.row(ADA, "INBOX", 2), w.whole(ADA, "INBOX", 3), w.row(ADA, "INBOX", 4)];
    let muted = done(&w, Command::Mute { rows: rows.clone() });
    assert_eq!((muted.count, muted.rows_failed), (2, 0), "two of the rows are in one conversation");
    w.app.commands.drain().unwrap();
    assert_eq!(unread(&w, "INBOX", &CONVERSATION), [false, false, false]);
    let again = done(&w, Command::Mute { rows: rows.clone() });
    assert_eq!((again.count, again.undo_group.clone()), (2, None), "muted already: nothing to take back");
    let back = undo(&w, &muted);
    assert_eq!((back.count, back.undone.as_deref()), (2, Some("Muted")));
    w.app.commands.drain().unwrap();
    assert_eq!(unread(&w, "INBOX", &CONVERSATION), [true, true, true]);
}

#[test]
fn rows_whose_mail_has_gone_are_counted_and_with_nothing_there_the_command_is_not_found() {
    let w = synced();
    let gone: RowName = mm_app::MessageCopy::new(99_999, "INBOX", 77).into();
    let archive = |rows| Command::File { verb: FilingVerb::Archive, rows };
    let filed = done(&w, archive(vec![gone.clone(), w.row(ADA, "INBOX", 4)]));
    assert_eq!((filed.count, filed.failed, filed.rows_failed), (1, 0, 1));
    let tomorrow = || SnoozeWhen::Preset(SnoozePreset::Tomorrow);
    for command in [
        archive(vec![gone.clone()]),
        Command::Move { to: "Archive".to_owned(), rows: vec![gone.clone()] },
        Command::Flag { flag: MailFlag::Seen, on: true, rows: vec![gone.clone()] },
        Command::Snooze { rows: vec![gone.clone()], when: tomorrow() },
        Command::Unsnooze { rows: vec![gone.clone()] },
        Command::Mute { rows: vec![gone.clone()] },
        Command::Unmute { rows: vec![gone.clone()] },
        Command::ReplyLater { on: true, rows: vec![gone.clone()] },
        Command::DismissFollowUp { rows: vec![gone] },
    ] {
        let word = command.word();
        let refused = run(&w.app, command);
        assert!(matches!(&refused, Err(Failure::Problem(no)) if no.kind == Kind::NotFound), "{word}: {refused:?}");
    }
    let nothing = run(&w.app, archive(Vec::new()));
    assert!(matches!(nothing, Err(Failure::Problem(no)) if no.kind == Kind::Refused), "a command about no row");
}

#[test]
fn an_undo_whose_server_is_away_says_so_and_can_be_tried_again() {
    let w = synced();
    let filed = done(&w, Command::File { verb: FilingVerb::Archive, rows: vec![w.row(ADA, "INBOX", 4)] });
    w.imap.away(true);
    let refused = run(&w.app, Command::Undo { group: filed.undo_group.clone() });
    assert!(matches!(&refused, Err(Failure::Problem(no)) if no.kind == Kind::Unreachable), "{refused:?}");
    w.imap.away(false);
    assert_eq!(undo(&w, &filed).count, 1);
    let nothing = run(&w.app, Command::Undo { group: filed.undo_group });
    assert!(matches!(nothing, Err(Failure::Problem(no)) if no.kind == Kind::NotFound), "it went back");
}
