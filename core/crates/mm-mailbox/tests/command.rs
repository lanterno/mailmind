//! What a command's row says, which copy of a message it is of, what reverses it and what the tray shows, and where a
//! filing verb sends a message and which way. Values in and values out: nothing here reaches a server.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mm_mailbox::command::{
    self, Command, LANDING, Landing, Message, Outcome, RETURNING, ServerCopy, idempotency_key, takes_a_move,
};
use mm_mailbox::destination::{Destination, MoveStrategy, Provider, Way, choose, resolve};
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
        message_key: Some(11),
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
        created_at: "2026-11-02T12:00:00+00:00".into(),
    }
}

// -- which copy it is of --

/// A change of the copy at `uid` in the Inbox, as that was numbered in `epoch`.
fn of(uid: Value, epoch: Value) -> Command {
    Command { params: json!({"uid": uid, "epoch": epoch}), ..row() }
}

#[test]
fn a_uid_names_its_copy_only_while_its_folder_is_numbered_as_it_was() {
    let seven = of(json!(5), json!(7));
    assert_eq!((seven.uid_in(Some(7)), seven.uid_in(Some(9))), (Some(5), None));
    // One either side doesn't say counts as the same.
    assert_eq!((seven.uid_in(None), seven.uid_in(Some(0))), (Some(5), Some(5)));
    assert_eq!(of(json!(5), json!(null)).uid_in(Some(9)), Some(5));
    assert_eq!(of(json!(null), json!(7)).uid_in(Some(7)), None);
}

#[test]
fn a_change_is_of_one_copy_of_a_folder_that_may_hold_the_message_twice() {
    let five = of(json!(5), json!(7));
    assert!(five.is_of("INBOX", Some(5)));
    assert!(!five.is_of("INBOX", Some(6)) && !five.is_of("Archive", Some(5)));
    // As far as either UID is known.
    assert!(five.is_of("INBOX", None) && of(json!(null), json!(7)).is_of("INBOX", Some(6)));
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
    assert_eq!(held.landed(), Some(copy.clone()));
    assert_eq!((copy.uid_in("Archive", Some(9)), copy.uid_in("Archive", Some(8))), (Some(41), None));
    assert_eq!((copy.uid_in("Trash", Some(9)), row().landed(), row().landing(LANDING)), (None, None, None));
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
        json!({"uid": 5, "epoch": 7, "seen": false, "subject": "Lunch", "thread_id": "rf:1"})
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
               "next_attempt_at": 0, "created_at": "2026-11-02T12:00:00+00:00"})
    );
}

#[test]
fn a_json_value_holds_something_unless_it_is_null_false_zero_or_empty() {
    for falsy in [json!(null), json!(false), json!(0), json!(0.0), json!(""), json!([]), json!({})] {
        assert!(!command::truthy(&falsy), "{falsy}");
    }
    for truthy in [json!(true), json!(1), json!("x"), json!([0]), json!({"a": 0})] {
        assert!(command::truthy(&truthy), "{truthy}");
    }
}

// -- where it goes --

fn playing<'a>(folders: &'a [(&'a str, &'a str)]) -> impl FnOnce(&[&str]) -> Result<Option<String>, ()> + 'a {
    move |roles| Ok(roles.iter().find_map(|role| folders.iter().find(|(r, _)| r == role).map(|(_, f)| (*f).to_owned())))
}

fn asked(roles: &[&str]) -> Result<Option<String>, ()> {
    panic!("no reason to ask for {roles:?}")
}

fn gmail() -> Provider {
    Provider::of_kind("gmail")
}

fn at(folder: &str) -> Destination {
    Destination::folder(Some(folder.into()))
}

#[test]
fn gmails_archive_goes_nowhere_and_asks_nothing() {
    let dropped = Destination { folder: None, drop_inbox_label: true };
    assert_eq!(resolve("archive", None, &gmail(), Some("Trash"), asked), Ok(dropped.clone()));
    assert_eq!(resolve("archive", Some("Receipts"), &gmail(), Some("Trash"), asked), Ok(dropped));
}

#[test]
fn elsewhere_an_archive_goes_to_the_archive_role_and_all_mail_only_without_one() {
    let plain = Provider::default();
    let both = [("archive", "Archive"), ("all", "All Mail")];
    assert_eq!(resolve("archive", None, &plain, None, playing(&both)), Ok(at("Archive")));
    assert_eq!(resolve("archive", None, &plain, None, playing(&[("all", "All Mail")])), Ok(at("All Mail")));
    assert_eq!(resolve("archive", None, &plain, None, playing(&[])), Ok(Destination::default()));
}

#[test]
fn a_folder_the_command_names_is_where_it_goes() {
    for kind in ["trash", "archive", "junk", "move"] {
        assert_eq!(resolve(kind, Some("Receipts"), &Provider::default(), Some("Trash"), asked), Ok(at("Receipts")));
    }
    assert_eq!(resolve("move", None, &Provider::default(), Some("Trash"), asked), Ok(Destination::default()));
}

#[test]
fn trash_and_junk_go_where_the_account_and_its_provider_say() {
    assert_eq!(resolve("trash", None, &gmail(), Some("[Gmail]/Trash"), asked), Ok(at("[Gmail]/Trash")));
    assert_eq!(resolve("junk", None, &gmail(), None, playing(&[("junk", "Junk")])), Ok(at("Junk")));
    assert_eq!(resolve("junk", None, &gmail(), None, playing(&[])), Ok(at("[Gmail]/Spam")));
    assert_eq!(resolve("junk", None, &Provider::default(), None, playing(&[])), Ok(Destination::default()));
}

// -- which way --

fn way(kind: &str, provider: &Provider, capabilities: &[&str], named: Option<&str>) -> MoveStrategy {
    let capabilities: Vec<String> = capabilities.iter().map(|c| (*c).to_owned()).collect();
    let find = |roles: &[&str]| -> Result<Option<String>, ()> {
        let first = roles.first().copied().unwrap_or_default();
        Ok(Some(format!("{}{}", first[..1].to_uppercase(), &first[1..])))
    };
    let place = resolve(kind, named, provider, Some("Trash"), find).unwrap_or_default();
    choose(kind, &place, &capabilities, provider.marks_trash_read, Some("Trash"))
}

#[test]
fn every_filing_but_gmails_archive_goes_as_the_server_offers() {
    for provider in [Provider::of_kind("gmail"), Provider::of_kind("proton"), Provider::of_kind("imap")] {
        for kind in ["trash", "archive", "junk", "move"] {
            if kind == "archive" && provider.archive_is_label_removal {
                continue;
            }
            assert_eq!(way(kind, &provider, &["IMAP4REV1", "MOVE"], Some("X")).way, Way::Move);
            assert_eq!(way(kind, &provider, &["IMAP4REV1", "UIDPLUS"], Some("X")).way, Way::Copy);
        }
    }
    let labels = MoveStrategy { way: Way::Labels, read_seen_first: false };
    assert_eq!(way("archive", &gmail(), &["MOVE"], Some("Archive")), labels);
    assert_eq!(way("archive", &gmail(), &[], None), labels);
}

#[test]
fn a_trash_reads_seen_first_only_where_the_server_will_mark_it_read() {
    let proton = Provider::of_kind("proton");
    assert!(way("trash", &proton, &["MOVE"], None).read_seen_first);
    assert!(way("trash", &proton, &[], None).read_seen_first);
    for kind in ["archive", "junk"] {
        assert!(!way(kind, &proton, &["MOVE"], None).read_seen_first, "{kind}");
    }
    assert!(!way("trash", &gmail(), &["MOVE"], None).read_seen_first);
    assert!(!way("trash", &Provider::of_kind("imap"), &["MOVE"], None).read_seen_first);
    assert!(way("move", &proton, &["MOVE"], Some("Trash")).read_seen_first);
    assert!(!way("move", &proton, &["MOVE"], Some("Folders/Clients")).read_seen_first);
    assert!(!way("move", &Provider::of_kind("imap"), &["MOVE"], Some("Trash")).read_seen_first);
}

#[test]
fn a_param_that_is_null_is_none() {
    let held = Command { params: json!({"epoch": null, "uid": 5}), ..row() };
    assert_eq!(held.param("epoch"), None);
    assert_eq!(held.param("uid"), Some(&Value::from(5)));
}
