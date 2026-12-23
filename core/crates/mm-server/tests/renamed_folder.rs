//! A folder a person renames while the change queue or an Undo names it, against an IMAP server on loopback: a move
//! into it and a mute in it are undone all the same, and what waits to be asked of its mail is asked in the folder it
//! is now.

#![allow(clippy::unwrap_used)]

mod stand_in;

use mm_kernel::errors::{Kind, Problem};
use mm_mailbox::folder_changes::{MAY_BE_RENAMED, NOT_REACHED};
use stand_in::{ADA, Unheard, World, note, world};

/// Ada's Inbox of a note and her Clients of another, synced, Clients opened once.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1))]);
    imap.add(ADA, "Clients", [(1, note(2))]);
    imap.held().offers = vec!["MOVE", "UIDPLUS"];
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w.opened(ADA, "Clients");
    w
}

/// Clients is Customers from now on.
fn renamed(w: &World) {
    w.app.folder_changes.rename(Some(ADA), Some("Clients"), Some("Customers")).unwrap();
}

#[test]
fn a_move_is_undone_after_the_folder_it_went_to_was_renamed() {
    let w = synced();
    let (_, accepting) = w.app.filing.move_rows("Clients", &[w.row(ADA, "INBOX", 1)], "g").unwrap();
    w.app.filing.try_accepted(accepting);
    assert_eq!((w.imap.ids_in(ADA, "INBOX").len(), w.imap.ids_in(ADA, "Clients").len()), (0, 2));
    renamed(&w);
    assert_eq!(w.app.undo.undo_group("g").unwrap().reversed, 1);
    assert_eq!(w.imap.ids_in(ADA, "INBOX"), ["<note-1@example.test>"]);
    assert_eq!(w.imap.ids_in(ADA, "Customers"), ["<note-2@example.test>"]);
}

#[test]
fn a_mute_is_undone_after_its_folder_was_renamed() {
    let w = synced();
    w.app.attention.muting.mute(&[w.row(ADA, "Clients", 1)], "g").unwrap();
    renamed(&w);
    assert_eq!(w.app.undo.undo_group("g").unwrap().reversed, 1);
    let customers = w.opened(ADA, "Customers").batch;
    assert!(customers.ranges[0].rows[0].unread, "as it was before the mute read it");
}

/// Its answer lost, a rename is asked after: one its server did is followed here, and one it didn't changed nothing. It
/// says so where that can't be asked.
#[test]
fn a_rename_that_went_unheard_is_asked_after() {
    for (unheard, said, now) in [
        (Unheard::Done, None, "Customers"),
        (Unheard::NotDone, Some(NOT_REACHED), "Clients"),
        (Unheard::DoneThenAway, Some(MAY_BE_RENAMED), "Clients"),
    ] {
        let w = synced();
        w.imap.held().rename_unheard = Some(unheard);
        let answer = w.app.folder_changes.rename(Some(ADA), Some("Clients"), Some("Customers"));
        let problem = said.map(|said| Problem::new(Kind::Unreachable, said).into());
        assert_eq!(answer.err(), problem, "{unheard:?}");
        assert_eq!(w.row(ADA, now, 1).copy.folder, now, "its mail is there");
    }
}

#[test]
fn what_waits_of_a_folders_mail_goes_in_the_folder_it_is_now() {
    let w = synced();
    w.imap.away(true);
    let row = [w.row(ADA, "Clients", 1)];
    let (_, starring) = w.app.filing.flag_rows("flagged", true, &row).unwrap();
    w.app.filing.try_accepted(starring);
    let (_, filing) = w.app.filing.move_rows("Clients", &[w.row(ADA, "INBOX", 1)], "g").unwrap();
    w.app.filing.try_accepted(filing);
    w.imap.away(false);
    renamed(&w);
    w.app.commands.release(ADA).unwrap();
    w.app.commands.drain().unwrap();
    assert!(w.imap.flags_of(ADA, "Customers", "<note-2@example.test>").contains("\\Flagged"));
    assert_eq!(w.imap.ids_in(ADA, "Customers").len(), 2, "with the one that was on its way there");
    assert_eq!(w.app.commands.list_open(50).unwrap()["waiting"], 0);
}
