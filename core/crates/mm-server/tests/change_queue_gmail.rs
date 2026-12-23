//! The change queue on Gmail (`queue_world`), whose folders are labels: a message is archived by the Inbox's label
//! coming off it, stays under its others and in All Mail, and is there under a UID of its own in each. All Mail holds
//! nothing of Spam's or the Trash's.

#![allow(clippy::unwrap_used)]

mod queue_world;

use mm_mailbox::command::Outcome;
use queue_world::{ALL_MAIL as ALL, Doing, GMAIL, Trouble, World, number};

const SPAM: &str = "[Gmail]/Spam";
const TRASH: &str = "[Gmail]/Trash";
const FOLDERS: [&str; 5] = ["INBOX", "Clients", ALL, SPAM, TRASH];

/// Each message by its words, under the labels it has, and `read` in.
fn holding_read(mail: &[(&str, &[&str])], read: &[&str]) -> World {
    let w = World::new(&["MOVE", "UIDPLUS", "CONDSTORE"]);
    for folder in FOLDERS {
        w.server.holds(GMAIL, folder, &[]);
        for (words, _) in mail.iter().filter(|(_, labels)| labels.contains(&folder)) {
            w.server.arrives(GMAIL, folder, &format!("<{words}@example.test>"), words);
        }
    }
    w.sync(GMAIL, read);
    w
}

/// The same, every folder read in.
fn holding(mail: &[(&str, &[&str])]) -> World {
    holding_read(mail, &FOLDERS)
}

/// The folders its server has a message in, and those it is listed in here.
fn both(w: &World, words: &str) -> (Vec<String>, Vec<String>) {
    let mut there: Vec<String> = w.server.at(GMAIL, words).into_iter().map(|(folder, _, _)| folder).collect();
    let shown = w.shown(GMAIL, words).into_iter().filter(|row| row.hidden.is_none());
    let mut listed: Vec<String> = shown.map(|row| row.folder).collect();
    there.sort();
    listed.sort();
    (there, listed)
}

/// Archived from `folder`'s list, all of it synced after.
fn archives(w: &World, words: &str, folder: &str, group: &str) {
    let pk = w.shown(GMAIL, words).into_iter().find(|row| row.folder == folder).unwrap().pk;
    assert_eq!(w.tries(&w.files("archive", pk, None, group).unwrap()), Outcome::Applied);
    w.sync(GMAIL, &FOLDERS);
}

fn same(folders: &[&str]) -> (Vec<String>, Vec<String>) {
    let folders: Vec<String> = folders.iter().map(|folder| (*folder).to_owned()).collect();
    (folders.clone(), folders)
}

#[test]
fn archived_from_the_inbox_or_from_a_label_a_message_leaves_the_inbox_and_keeps_its_label() {
    for from in ["INBOX", "Clients", ALL] {
        let w = holding(&[("one", &["INBOX", "Clients", ALL]), ("two", &["INBOX", ALL])]);
        archives(&w, "one", from, "g");
        assert_eq!(both(&w, "one"), same(&["Clients", ALL]), "from {from}");
        assert!(w.undone("g").is_ok());
        assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "from {from}, and back");
        assert_eq!(both(&w, "two"), same(&["INBOX", ALL]));
    }
}

/// One that isn't in the Inbox is archived already: nothing changes, nor does its Undo put it there.
#[test]
fn one_that_was_out_of_the_inbox_already_stays_as_it_is() {
    let w = holding(&[("one", &["Clients", ALL])]);
    archives(&w, "one", "Clients", "g");
    assert_eq!(both(&w, "one"), same(&["Clients", ALL]));
    assert!(w.undone("g").is_ok());
    w.sync(GMAIL, &FOLDERS);
    assert_eq!(both(&w, "one"), same(&["Clients", ALL]));
}

/// The Inbox wasn't read here as its label was, or not down to this message yet: its server says it is there.
#[test]
fn archived_from_a_label_a_message_goes_back_to_an_inbox_never_read_here() {
    let w = holding_read(&[("one", &["INBOX", "Clients", ALL])], &["Clients", ALL]);
    let pk = w.shown(GMAIL, "one").into_iter().find(|row| row.folder == "Clients").unwrap().pk;
    assert_eq!(w.tries(&w.files("archive", pk, None, "g").unwrap()), Outcome::Applied);
    assert_eq!(both(&w, "one"), same(&["Clients", ALL]));
    assert!(w.undone("g").is_ok());
    w.sync(GMAIL, &FOLDERS);
    assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]));
}

/// Gmail did what an Undo asked and wasn't heard, and gave the message the UID it had in the Inbox.
#[test]
fn an_undo_done_unheard_is_found_done_as_it_is_asked_again() {
    let w = holding(&[("one", &["INBOX", ALL]), ("two", &["INBOX", ALL])]);
    let pk = w.shown(GMAIL, "one").into_iter().find(|row| row.folder == "INBOX").unwrap().pk;
    assert_eq!(w.tries(&w.files("trash", pk, None, "g").unwrap()), Outcome::Applied);
    w.server.meets(GMAIL, "MOVE", Trouble::DoneUnheard);
    assert!(w.undone("g").is_err());
    w.later(61);
    assert!(w.undone("g").is_ok());
    w.sync(GMAIL, &FOLDERS);
    assert_eq!(both(&w, "one"), same(&["INBOX", ALL]));
}

/// The same, never asked again: the message is in the Inbox under a UID that no sync would look for as new mail's.
#[test]
fn an_undo_done_unheard_shows_where_its_message_is() {
    for (kind, verb) in [("trash", "MOVE"), ("archive", "STORE")] {
        let w = holding(&[("one", &["INBOX", ALL]), ("two", &["INBOX", ALL])]);
        assert_eq!(w.tries(&w.files(kind, w.shown(GMAIL, "one")[0].pk, None, "g").unwrap()), Outcome::Applied);
        w.sync(GMAIL, &FOLDERS);
        w.server.meets(GMAIL, verb, Trouble::DoneUnheard);
        assert!(w.undone("g").is_err(), "{kind}");
        w.sync(GMAIL, &FOLDERS);
        FOLDERS.iter().for_each(|folder| w.reconcile(GMAIL, folder));
        assert_eq!(both(&w, "one"), same(&["INBOX", ALL]), "{kind}");
    }
}

/// The Inbox's copy is on its way out of it already: an archive asked under the label is of the label's.
#[test]
fn archived_from_a_label_a_message_on_its_way_out_of_the_inbox_goes_where_it_was_going() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
    let pk = |folder: &str| w.shown(GMAIL, "one").into_iter().find(|row| row.folder == folder).unwrap().pk;
    w.server.meets(GMAIL, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.files("archive", pk("INBOX"), None, "g").unwrap()), Outcome::Queued);
    assert_eq!(w.tries(&w.files("archive", pk("Clients"), None, "h").unwrap()), Outcome::Applied);
    assert_eq!(w.queue().len(), 2, "each a change of its own");
    assert!(w.shown(GMAIL, "one").iter().any(|row| row.folder == "INBOX" && row.hidden == Some(1)));
}

/// Gmail has what is in Spam or the Trash under no label: whichever list it was asked in, the message leaves them all
/// at once, and where it was in the Inbox its Undo has it there again.
#[test]
fn thrown_away_from_any_list_a_message_leaves_them_all() {
    for (kind, to) in [("trash", TRASH), ("junk", SPAM)] {
        for (from, back) in [("INBOX", vec!["INBOX", ALL]), ("Clients", vec!["Clients", "INBOX", ALL])] {
            let w = holding(&[("one", &["INBOX", "Clients", ALL]), ("two", &["INBOX", "Clients", ALL])]);
            let pk = w.shown(GMAIL, "one").into_iter().find(|row| row.folder == from).unwrap().pk;
            let thrown = w.files(kind, pk, None, "g").unwrap();
            assert_eq!(both(&w, "one").1, [""; 0], "{kind} from {from}, not asked of its server yet");
            assert_eq!(w.tries(&thrown), Outcome::Applied);
            assert_eq!(both(&w, "one"), same(&[to]), "{kind} from {from}");
            assert!(w.undone("g").is_ok());
            w.sync(GMAIL, &FOLDERS);
            assert_eq!(both(&w, "one"), same(&back), "{kind} from {from}, and back");
            assert_eq!(both(&w, "two"), same(&["Clients", "INBOX", ALL]));
        }
    }
}

/// Given back before it went, whether its server was asked or not, it is listed everywhere it was. Of two mails under
/// one Message-ID, which of them another list shows can't be told, so the one thrown away leaves the list it was asked
/// in alone.
#[test]
fn one_not_thrown_away_in_the_end_is_listed_as_it_was() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
    let thrown = |group: &str| w.files("trash", w.shown(GMAIL, "one")[0].pk, None, group).unwrap();
    thrown("g");
    assert!(w.undone("g").is_ok());
    assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]));
    w.server.meets(GMAIL, "MOVE", Trouble::Lost);
    assert_eq!(w.tries(&thrown("g")), Outcome::Queued);
    assert!(w.undone("g").is_ok());
    assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "its server asked");

    w.server.arrives(GMAIL, "INBOX", "<one@example.test>", "its twin");
    w.server.arrives(GMAIL, ALL, "<one@example.test>", "its twin");
    w.sync(GMAIL, &FOLDERS);
    thrown("h");
    assert_eq!(both(&w, "one").1, ["Clients", ALL]);
    assert_eq!(both(&w, "its twin").1, ["INBOX", ALL]);
}

/// A mail in Spam under the Message-ID of one in the Inbox, as spam passes for another's, or in a Trash that its server
/// calls otherwise: each is archived as itself.
#[test]
fn archived_from_spam_or_the_trash_a_mail_is_not_taken_for_the_one_in_the_inbox() {
    let folders = ["INBOX", ALL, SPAM, "[Gmail]/Bin"];
    for from in &folders[2..] {
        let w = holding(&[("one", &["INBOX", ALL])]);
        w.server.rename(GMAIL, TRASH, "[Gmail]/Bin");
        w.server.arrives(GMAIL, from, "<one@example.test>", "forged");
        w.sync(GMAIL, &folders);
        let forged = w.shown(GMAIL, "forged")[0].pk;
        assert_eq!(w.tries(&w.files("archive", forged, None, "g").unwrap()), Outcome::Applied);
        w.sync(GMAIL, &folders);
        assert_eq!((both(&w, "forged"), both(&w, "one")), (same(&[ALL]), same(&["INBOX", ALL])), "from {from}");
    }
}

/// A message wrongly in Spam, or thrown away, is archived to keep it, and goes back there with its Undo.
#[test]
fn archived_from_spam_or_the_trash_a_message_is_kept() {
    for from in [SPAM, TRASH] {
        let w = holding(&[("one", &["INBOX", ALL]), ("wanted", &[from])]);
        archives(&w, "wanted", from, "g");
        assert_eq!(both(&w, "wanted"), same(&[ALL]), "from {from}");
        assert!(w.undone("g").is_ok());
        assert_eq!(both(&w, "wanted"), same(&[from]));
    }
}

/// An answer lost at any step of an archive or of its Undo leaves it done once, and taken back.
#[test]
fn an_archive_and_its_undo_are_done_once_whatever_answer_is_lost() {
    for (as_undone, verb) in [(false, "STORE"), (false, "SELECT"), (true, "STORE"), (true, "SELECT")] {
        let w = holding(&[("one", &["INBOX", ALL]), ("two", &["INBOX", ALL])]);
        let archived = w.files("archive", w.shown(GMAIL, "one")[0].pk, None, "g").unwrap();
        if !as_undone {
            w.server.meets(GMAIL, verb, Trouble::DoneUnheard);
        }
        w.tries(&archived);
        if as_undone {
            w.server.meets(GMAIL, verb, Trouble::DoneUnheard);
        }
        let first = w.undone("g").is_ok();
        w.later(61);
        assert!(w.undone("g").is_ok() != first, "{verb}, as it was undone {as_undone}: once");
        w.passes();
        w.sync(GMAIL, &FOLDERS);
        assert_eq!(both(&w, "one"), same(&["INBOX", ALL]), "{verb}, as it was undone {as_undone}");
    }
}

fn pk(w: &World, words: &str, folder: &str) -> i64 {
    w.shown(GMAIL, words).into_iter().find(|row| row.folder == folder).unwrap().pk
}

/// Another client archives the message of these words.
fn archived_elsewhere(w: &World, words: &str) {
    let (folder, uid, _) = w.server.at(GMAIL, words).into_iter().find(|(folder, ..)| folder == "INBOX").unwrap();
    w.server.another_client(&Doing::Label { account: GMAIL.to_owned(), folder, uids: vec![uid], add: false });
}

/// One picks Spam as any folder, and the Inbox has it again all the same.
#[test]
fn moved_to_spam_by_name_a_message_goes_and_comes_back_as_junk_does() {
    for (kind, to) in [("junk", None), ("move", Some(SPAM)), ("trash", None), ("move", Some(TRASH))] {
        let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
        let filed = w.files(kind, pk(&w, "one", "Clients"), to, "g").unwrap();
        assert_eq!(both(&w, "one").1, Vec::<String>::new(), "{kind} {to:?}");
        assert_eq!(w.tries(&filed), Outcome::Applied);
        assert!(w.undone("g").is_ok());
        w.sync(GMAIL, &FOLDERS);
        assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "{kind} {to:?}");
    }
}

/// A mail in Spam or the Trash is under no label, so whatever has its Message-ID elsewhere is another.
#[test]
fn a_mail_thrown_out_of_spam_takes_no_other_with_it() {
    for (kind, from) in [("trash", SPAM), ("junk", TRASH)] {
        let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
        w.server.arrives(GMAIL, from, "<one@example.test>", "forged");
        w.sync(GMAIL, &FOLDERS);
        let filed = w.files(kind, pk(&w, "forged", from), None, "g").unwrap();
        assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "{kind} from {from}");
        assert_eq!(w.tries(&filed), Outcome::Applied);
        assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "{kind} from {from}, once it went");
    }
}

/// Filed as junk where it is already, a mail has nowhere to come back from: a COPY of it to the folder it is in is no
/// other on Gmail, and what follows one, the original's removal, would lose it.
#[test]
fn junk_in_spam_and_taken_back_is_there_still() {
    for (kind, folder) in [("junk", SPAM), ("trash", TRASH)] {
        let w = holding(&[("one", &[folder])]);
        assert_eq!(w.tries(&w.files(kind, pk(&w, "one", folder), None, "g").unwrap()), Outcome::Applied);
        w.server.meets(GMAIL, "MOVE", Trouble::No);
        assert!(w.undone("g").is_ok());
        w.sync(GMAIL, &FOLDERS);
        assert_eq!(both(&w, "one"), same(&[folder]), "{kind}");
    }
}

/// Though it says the same as the one it stands for, too.
#[test]
fn a_mail_in_spam_that_copies_another_hides_nothing_of_it() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
    w.server.arrives(GMAIL, SPAM, "<one@example.test>", "one");
    w.sync(GMAIL, &FOLDERS);
    w.files("trash", pk(&w, "one", SPAM), None, "g").unwrap();
    assert_eq!(both(&w, "one").1, same(&["Clients", "INBOX", ALL]).1);
}

/// Nor does one thrown away take a mail under another label that only has its Message-ID.
#[test]
fn another_mail_under_its_message_id_stays_where_it_is() {
    let w = holding(&[("one", &["INBOX", ALL])]);
    for folder in ["Clients", ALL] {
        w.server.arrives(GMAIL, folder, "<one@example.test>", "its twin");
    }
    w.sync(GMAIL, &FOLDERS);
    assert_eq!(w.tries(&w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap()), Outcome::Applied);
    w.sync(GMAIL, &FOLDERS);
    assert_eq!(both(&w, "its twin"), same(&["Clients", ALL]));
}

/// Archived in another client before this one was told, it isn't there to be thrown away: it is listed where it is,
/// whether or not a mail under its Message-ID is in the Trash.
#[test]
fn one_that_had_left_the_inbox_by_anothers_doing_is_listed_where_it_is() {
    for forged in [false, true] {
        let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
        if forged {
            w.server.arrives(GMAIL, TRASH, "<one@example.test>", "forged");
            w.sync(GMAIL, &FOLDERS);
        }
        archived_elsewhere(&w, "one");
        assert_eq!(w.tries(&w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap()), Outcome::Applied);
        assert_eq!(both(&w, "one"), same(&["Clients", ALL]), "forged {forged}");
    }
}

/// The same as the trash waits for its next try: it is nowhere the trash would have taken it.
#[test]
fn one_that_left_the_inbox_between_two_tries_is_listed_where_it_is() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
    w.server.meets(GMAIL, "MOVE", Trouble::Lost);
    assert_eq!(w.tries(&w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap()), Outcome::Queued);
    archived_elsewhere(&w, "one");
    w.passes();
    assert_eq!(both(&w, "one"), same(&["Clients", ALL]));
}

/// A trash waits as the Inbox is numbered afresh and lists its message again, and an archive is asked in its place.
#[test]
fn what_a_trash_hid_is_listed_again_as_an_archive_takes_its_place() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL]), ("two", &["INBOX", ALL])]);
    w.server.meets(GMAIL, "LOGIN", Trouble::Lost);
    assert_eq!(w.tries(&w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap()), Outcome::Queued);
    w.server.renumber(GMAIL, "INBOX", &["two", "one"]);
    w.sync(GMAIL, &["INBOX"]);
    assert_eq!(w.tries(&w.files("archive", pk(&w, "one", "INBOX"), None, "h").unwrap()), Outcome::Applied);
    assert_eq!(both(&w, "one"), same(&["Clients", ALL]));
}

/// The same trash, asked and never done, taken back or discarded instead.
#[test]
fn a_trash_that_never_went_is_taken_back_under_every_label() {
    for undo in [true, false] {
        let w = holding(&[("one", &["INBOX", "Clients", ALL]), ("two", &["INBOX", ALL])]);
        w.server.meets(GMAIL, "MOVE", Trouble::Lost);
        let thrown = w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap();
        assert_eq!(w.tries(&thrown), Outcome::Queued);
        w.server.renumber(GMAIL, "INBOX", &["two", "one"]);
        w.sync(GMAIL, &["INBOX"]);
        assert!(if undo { w.undone("g").is_ok() } else { w.discards(GMAIL, number(&thrown)).is_ok() });
        assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]), "undo {undo}");
    }
}

#[test]
fn a_refused_trash_tried_again_leaves_every_list_again() {
    let w = holding(&[("one", &["INBOX", "Clients", ALL])]);
    w.server.meets(GMAIL, "MOVE", Trouble::No);
    w.server.meets(GMAIL, "COPY", Trouble::No);
    let thrown = w.files("trash", pk(&w, "one", "INBOX"), None, "g").unwrap();
    assert_eq!(w.tries(&thrown), Outcome::Refused);
    assert_eq!(both(&w, "one"), same(&["Clients", "INBOX", ALL]));
    assert!(w.commands.retry(number(&thrown)).unwrap());
    assert_eq!(both(&w, "one").1, Vec::<String>::new());
    w.passes();
    assert_eq!(both(&w, "one"), same(&[TRASH]));
}
