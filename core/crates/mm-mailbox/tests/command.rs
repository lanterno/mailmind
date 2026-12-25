//! What a command's row says, which copy of a message it is of, what reverses it and what the tray shows, and where a
//! filing verb sends a message and which way. Values in and values out: nothing here reaches a server.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mm_mailbox::command::{
    self, At, Command, LANDING, Landing, Message, Outcome, RETURNING, ServerCopy, TOGETHER, idempotency_key, runs,
    takes_a_move,
};
use mm_mailbox::destination::{Destination, Provider, resolve};
use serde_json::{Value, json};

fn message() -> Message {
    Message {
        pk: 3,
        account: "ada@example.test".into(),
        folder: "INBOX".into(),
        uid: 5,
        message_id: Some("<m@example.test>".into()),
        subject: Some("Lunch".into()),
        from_name: Some("Ada".into()),
        from_addr: Some("ada@example.test".into()),
        thread_id: Some("rf:1".into()),
        pending_removal: None,
        flags: [1, 0, 0, 0, 0],
    }
}

fn row() -> Command {
    Command {
        id: 1,
        account: "a@example.test".into(),
        kind: "flag".into(),
        message_id: "<m@example.test>".into(),
        src_folder: "INBOX".into(),
        dest: None,
        params: json!({"flags": {"seen": true}}),
        state: "error".into(),
        attempts: 3,
        next_attempt_at: 0,
        silent_until: 0,
        applied: false,
        begun: false,
        outcome: json!({}),
        last_error: Some("refused".into()),
    }
}

// -- what goes together --

#[test]
fn moves_alike_go_together_and_anything_else_alone_in_the_order_asked() {
    let archive = |id: i64| Command { id, kind: "archive".into(), state: "queued".into(), ..row() };
    let to = |id: i64, dest: &str| Command { kind: "move".into(), dest: Some(dest.into()), ..archive(id) };
    let changes = [
        archive(1),
        to(2, "Clients"),
        archive(3),
        Command { src_folder: "Clients".into(), ..archive(4) },
        Command { account: "b@example.test".into(), ..archive(5) },
        to(6, "Travel"),
        to(7, "Clients"),
        // One a try has begun asks first what became of it.
        Command { begun: true, ..archive(8) },
        archive(9),
        // A mark goes before a move of its message asked after it.
        Command { id: 10, ..row() },
        Command { id: 11, ..row() },
        archive(12),
        archive(13),
    ];
    let together: [&[i64]; 9] = [&[1, 3, 9], &[2, 7], &[4], &[5], &[6], &[8], &[10], &[11], &[12, 13]];
    assert_eq!(runs(&changes), together);
}

#[test]
fn no_more_go_together_than_a_turn_of_the_gate_takes() {
    let last = 2 * i64::try_from(TOGETHER).unwrap() + 1;
    let many: Vec<Command> = (1..=last).map(|id| Command { id, kind: "trash".into(), ..row() }).collect();
    assert_eq!(runs(&many).iter().map(Vec::len).collect::<Vec<_>>(), [TOGETHER, TOGETHER, 1]);
}

// -- which copy it is of --

/// A change of the copy at `uid` in the Inbox, as that was numbered in `epoch`.
fn of(uid: Value, epoch: Value) -> Command {
    Command { params: json!({"uid": uid, "epoch": epoch}), ..row() }
}

#[test]
fn a_uid_names_its_copy_only_while_its_folder_is_numbered_as_it_was() {
    let seven = of(json!(5), json!(7));
    assert_eq!((seven.at().uid_now(Some(7)), seven.at().uid_now(Some(9))), (Some(5), None));
    // One either side doesn't say counts as the same.
    assert_eq!((seven.at().uid_now(None), seven.at().uid_now(Some(0))), (Some(5), Some(5)));
    assert_eq!(of(json!(5), json!(null)).at().uid_now(Some(9)), Some(5));
    assert_eq!(of(json!(null), json!(7)).at().uid_now(Some(7)), None);
}

#[test]
fn a_change_is_of_one_copy_of_a_folder_that_may_hold_the_message_twice() {
    let in_folder = |folder, uidvalidity, uid| At { folder, uidvalidity, uid };
    let five = of(json!(5), json!(7));
    assert!(five.at().may_be(in_folder("INBOX", Some(7), Some(5))));
    assert!(!five.at().may_be(in_folder("INBOX", Some(7), Some(6))));
    assert!(!five.at().may_be(in_folder("Archive", Some(7), Some(5))));
    // Where either UID isn't known, or the folder was numbered afresh between the two, it may be.
    assert!(five.at().may_be(in_folder("INBOX", Some(7), None)));
    assert!(of(json!(null), json!(7)).at().may_be(in_folder("INBOX", Some(7), Some(6))));
    assert!(five.at().may_be(in_folder("INBOX", Some(9), Some(6))));
}

#[test]
fn where_a_copy_landed_and_was_going_to_is_read_back_as_it_was_written() {
    let copy = ServerCopy { folder: "Archive".into(), uidvalidity: Some(9), uid: 41 };
    let (there, back) = (Landing { uidvalidity: 9, next: 41 }, Landing { uidvalidity: 7, next: 6 });
    let held = Command {
        params: json!({(LANDING): there.stored(), (RETURNING): back.stored()}),
        outcome: json!({"copy": copy.stored()}),
        ..row()
    };
    assert_eq!((held.landing(LANDING), held.landing(RETURNING)), (Some(there), Some(back)));
    assert_eq!((held.landed(), row().landed(), row().landing(LANDING)), (Some(copy), None, None));
}

// -- accepting a move --

#[test]
fn a_key_goes_by_the_message_id_and_else_the_row() {
    assert_eq!(
        idempotency_key("trash", "a@example.test", "<m@example.test>", 3, "r"),
        "trash:a@example.test:<m@example.test>:r"
    );
    assert_eq!(idempotency_key("trash", "a@example.test", "", 3, "r"), "trash:a@example.test:3:r");
}

#[test]
fn a_message_going_or_there_already_is_not_taken() {
    let going = Message { pending_removal: Some(4), ..message() };
    assert!(takes_a_move(&message(), None) && takes_a_move(&message(), Some("Receipts")));
    assert!(!takes_a_move(&going, None) && !takes_a_move(&message(), Some("INBOX")));
}

#[test]
fn what_a_move_keeps_of_its_message() {
    let unread = Message { flags: [0; 5], ..message() };
    assert_eq!(
        command::move_params(&unread, Some(7)),
        json!({"uid": 5, "epoch": 7, "seen": false, "subject": "Lunch"})
    );
}

#[test]
fn a_flag_change_keeps_the_flags_it_replaces() {
    let params = command::flag_params(&message(), None, &[("seen", false), ("flagged", true)]);
    assert_eq!(params["flags"], json!({"seen": false, "flagged": true}));
    assert_eq!(params["was"], json!({"seen": true, "flagged": false}));
    assert_eq!(command::flags_of(params.get("was")), vec![("seen".to_owned(), true), ("flagged".to_owned(), false)]);
}

// -- what reverses it, and the tray --

#[test]
fn an_undo_entry_names_its_command_and_says_how_to_show_it() {
    let entry = command::undo_entry("junk", 9, &message()).unwrap();
    assert_eq!(
        entry,
        json!({"kind": "move", "command": 9, "account": "ada@example.test", "label": "Marked junk",
               "subject": "Lunch", "who": "Ada"})
    );
    assert_eq!(command::reversed_by(&entry), Some(9));
    assert_eq!(command::reversed_by(&json!({"kind": "snooze"})), None);
    let nameless = Message { from_name: Some(String::new()), ..message() };
    assert_eq!(command::undo_entry("move", 9, &nameless).unwrap()["who"], "ada@example.test");
    // Nothing would find it again on a server that doesn't say where it puts a copy.
    assert_eq!(command::undo_entry("trash", 9, &Message { message_id: None, ..message() }), None);
}

#[test]
fn a_row_given_up_on_says_why() {
    assert_eq!(command::why_given_up(Outcome::Removed), "account removed");
    assert_eq!(command::why_given_up(Outcome::Refused), "refused");
    assert!(Outcome::NoFolder.wont_happen() && !Outcome::Queued.wont_happen() && !Outcome::Cancelled.wont_happen());
}

#[test]
fn the_tray_counts_a_try_as_waiting() {
    let counts: BTreeMap<String, i64> =
        [("queued", 2), ("running", 1), ("error", 4)].map(|(k, v)| (k.into(), v)).into();
    assert_eq!(command::tray_counts(&counts), (3, 4));
    assert_eq!(command::tray_counts(&BTreeMap::new()), (0, 0));
}

#[test]
fn the_tray_shows_a_change_as_the_page_reads_it() {
    assert_eq!(
        command::tray_item(&row(), &json!("Lunch")),
        json!({"id": 1, "account": "a@example.test", "op": "flag", "folder": "INBOX", "dest": null,
               "flags": {"seen": true}, "state": "error", "attempts": 3, "error": "refused", "subject": "Lunch",
               "next_attempt_at": 0})
    );
}

// -- where it goes --

fn playing<'a>(folders: &'a [(&'a str, &'a str)]) -> impl Fn(&[&str]) -> Result<Option<String>, ()> + 'a {
    move |roles| Ok(roles.iter().find_map(|role| folders.iter().find(|(r, _)| r == role).map(|(_, f)| (*f).to_owned())))
}

fn asked(roles: &[&str]) -> Result<Option<String>, ()> {
    panic!("no reason to ask for {roles:?}")
}

fn gmail() -> Provider {
    Provider::of_kind("gmail")
}

fn at(folder: &str) -> Destination {
    Destination { folder: Some(folder.into()), ..Destination::default() }
}

#[test]
fn gmails_archive_goes_nowhere_and_asks_nothing() {
    let dropped = Destination { drop_inbox_label: true, ..Destination::default() };
    assert_eq!(resolve("archive", "INBOX", None, &gmail(), Some("Trash"), asked), Ok(dropped.clone()));
    assert_eq!(resolve("archive", "INBOX", Some("Receipts"), &gmail(), Some("Trash"), asked), Ok(dropped));
}

/// Nothing of Spam's or the Trash's is in All Mail, so out of either a message is moved there. Under a label it is
/// there already.
#[test]
fn gmails_archive_out_of_spam_or_the_trash_goes_to_all_mail() {
    let folders = [("all", "[Gmail]/All Mail"), ("junk", "[Gmail]/Spam")];
    let archive = |from: &str| resolve("archive", from, None, &gmail(), Some("[Gmail]/Trash"), playing(&folders));
    for from in ["[Gmail]/Spam", "[Gmail]/Trash"] {
        assert_eq!(archive(from), Ok(at("[Gmail]/All Mail")));
    }
    assert!(archive("Clients").is_ok_and(|to| to.drop_inbox_label && to.folder.is_none()));
}

#[test]
fn elsewhere_an_archive_goes_to_the_archive_role_and_all_mail_only_without_one() {
    let plain = Provider::default();
    let both = [("archive", "Archive"), ("all", "All Mail")];
    assert_eq!(resolve("archive", "INBOX", None, &plain, None, playing(&both)), Ok(at("Archive")));
    assert_eq!(resolve("archive", "INBOX", None, &plain, None, playing(&[("all", "All Mail")])), Ok(at("All Mail")));
    assert_eq!(resolve("archive", "INBOX", None, &plain, None, playing(&[])), Ok(Destination::default()));
}

#[test]
fn a_folder_the_command_names_is_where_it_goes() {
    for kind in ["trash", "archive", "junk", "move"] {
        assert_eq!(
            resolve(kind, "INBOX", Some("Receipts"), &Provider::default(), Some("Trash"), asked),
            Ok(at("Receipts"))
        );
    }
    assert_eq!(resolve("move", "INBOX", None, &Provider::default(), Some("Trash"), asked), Ok(Destination::default()));
}

#[test]
fn trash_and_junk_go_where_the_account_and_its_provider_say() {
    let outside = |folder: &str| Ok(Destination { drops_every_label: true, ..at(folder) });
    assert_eq!(resolve("trash", "INBOX", None, &gmail(), Some("[Gmail]/Trash"), asked), outside("[Gmail]/Trash"));
    assert_eq!(resolve("junk", "INBOX", None, &gmail(), None, playing(&[("junk", "Junk")])), outside("Junk"));
    assert_eq!(resolve("junk", "INBOX", None, &gmail(), None, playing(&[])), outside("[Gmail]/Spam"));
    assert_eq!(resolve("junk", "INBOX", None, &Provider::default(), None, playing(&[])), Ok(Destination::default()));
}

/// Bridge sets \Seen on what lands in Trash, whichever verb sent it.
#[test]
fn a_trash_is_marked_read_only_where_the_server_marks_it() {
    let marks_read = |kind: &str, provider: &str, named: Option<&str>| {
        let find = |_: &[&str]| -> Result<Option<String>, ()> { Ok(Some("Elsewhere".to_owned())) };
        resolve(kind, "INBOX", named, &Provider::of_kind(provider), Some("Trash"), find).unwrap_or_default().marks_read
    };
    assert!(marks_read("trash", "proton", None) && marks_read("move", "proton", Some("Trash")));
    for (kind, provider, named) in [
        ("archive", "proton", None),
        ("junk", "proton", None),
        ("move", "proton", Some("Folders/Clients")),
        ("trash", "gmail", None),
        ("trash", "imap", None),
        ("move", "imap", Some("Trash")),
    ] {
        assert!(!marks_read(kind, provider, named), "{provider}'s {kind} to {named:?}");
    }
}

#[test]
fn a_param_that_is_null_is_none() {
    let held = Command { params: json!({"epoch": null, "uid": 5}), ..row() };
    assert_eq!(held.param("epoch"), None);
    assert_eq!(held.param("uid"), Some(&Value::from(5)));
}
