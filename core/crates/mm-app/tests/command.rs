//! The commands as JSON: the shape a shell writes each in, read back as the command it is, and the answer they share.

#![allow(clippy::unwrap_used)]

use mm_app::{
    Command, CommandDone, FilingVerb, MailConversation, MailFlag, MessageCopy, MessageKey, RowName, SnoozePreset,
    SnoozeUntil, SnoozeWhen,
};
use serde_json::{Value, json};

fn copy(key: i64, uid: i64) -> MessageCopy {
    MessageCopy { key: MessageKey(key), folder: "INBOX".to_owned(), uid }
}

/// A row that stands for its own message.
fn row(key: i64, uid: i64) -> RowName {
    RowName { copy: copy(key, uid), conversation: None }
}

/// A row that stands for its whole conversation, Ada's `t1`.
fn whole(key: i64, uid: i64) -> RowName {
    let conversation = MailConversation { account: "ada@example.test".to_owned(), thread_id: "t1".to_owned() };
    RowName { copy: copy(key, uid), conversation: Some(conversation) }
}

/// The rows as they are written.
fn row_json(key: i64, uid: i64) -> Value {
    json!({"copy": {"key": key, "folder": "INBOX", "uid": uid}})
}

fn whole_json(key: i64, uid: i64) -> Value {
    json!({"copy": {"key": key, "folder": "INBOX", "uid": uid},
           "conversation": {"account": "ada@example.test", "thread_id": "t1"}})
}

/// `command` written as JSON is `written`, and `written` reads back as `command`.
fn both_ways(command: Command, written: Value) {
    assert_eq!(serde_json::to_value(&command).unwrap(), written);
    assert_eq!(serde_json::from_value::<Command>(written).unwrap(), command);
}

#[test]
fn rows_filed_name_their_copies_and_the_conversation_each_stands_for() {
    both_ways(
        Command::File { verb: FilingVerb::Archive, rows: vec![whole(7, 70), row(8, 80)] },
        json!({"command": "file", "verb": "archive", "rows": [whole_json(7, 70), row_json(8, 80)]}),
    );
    both_ways(
        Command::Move { to: "Clients".to_owned(), rows: vec![row(7, 70)] },
        json!({"command": "move", "to": "Clients", "rows": [row_json(7, 70)]}),
    );
}

#[test]
fn a_mark_and_a_snooze_are_said_beside_the_rows_they_are_about() {
    let rows = json!([row_json(7, 70)]);
    both_ways(
        Command::Flag { flag: MailFlag::Seen, on: false, rows: vec![row(7, 70)] },
        json!({"command": "flag", "flag": "seen", "on": false, "rows": rows}),
    );
    for (when, written) in [
        (SnoozeWhen::Preset(SnoozePreset::NextWeek), json!({"preset": "next_week"})),
        (SnoozeWhen::Until(SnoozeUntil::Seconds(1_793_692_800)), json!({"until": 1_793_692_800})),
        (
            SnoozeWhen::Until(SnoozeUntil::Text("2026-11-03T08:00:00".to_owned())),
            json!({"until": "2026-11-03T08:00:00"}),
        ),
    ] {
        both_ways(
            Command::Snooze { rows: vec![row(7, 70)], when },
            json!({"command": "snooze", "rows": rows, "when": written}),
        );
    }
    both_ways(Command::Unsnooze { rows: vec![row(7, 70)] }, json!({"command": "unsnooze", "rows": rows}));
}

#[test]
fn what_a_conversation_is_to_a_person_is_said_of_the_rows_it_is_in() {
    let whole = || vec![whole(7, 70)];
    let rows = json!([whole_json(7, 70)]);
    both_ways(Command::Opened { rows: whole() }, json!({"command": "opened", "rows": rows}));
    both_ways(Command::Mute { rows: whole() }, json!({"command": "mute", "rows": rows}));
    both_ways(Command::Unmute { rows: whole() }, json!({"command": "unmute", "rows": rows}));
    both_ways(
        Command::ReplyLater { on: true, rows: whole() },
        json!({"command": "reply_later", "on": true, "rows": rows}),
    );
    both_ways(Command::DismissFollowUp { rows: whole() }, json!({"command": "dismiss_follow_up", "rows": rows}));
}

#[test]
fn an_undo_names_its_group_or_nothing_and_a_change_its_id() {
    both_ways(Command::Undo { group: None }, json!({"command": "undo"}));
    both_ways(Command::Undo { group: Some("g1".to_owned()) }, json!({"command": "undo", "group": "g1"}));
    both_ways(Command::RetryChange { id: 5 }, json!({"command": "retry_change", "id": 5}));
    both_ways(Command::DiscardChange { id: 5 }, json!({"command": "discard_change", "id": 5}));
}

#[test]
fn each_command_says_its_word_and_the_rows_it_is_about() {
    let rows = || vec![row(7, 70)];
    let when = SnoozeWhen::Preset(SnoozePreset::Tomorrow);
    for command in [
        Command::File { verb: FilingVerb::Trash, rows: rows() },
        Command::Move { to: "Clients".to_owned(), rows: rows() },
        Command::Flag { flag: MailFlag::Flagged, on: true, rows: rows() },
        Command::Opened { rows: rows() },
        Command::Snooze { rows: rows(), when },
        Command::Unsnooze { rows: rows() },
        Command::Mute { rows: rows() },
        Command::Unmute { rows: rows() },
        Command::ReplyLater { on: false, rows: rows() },
        Command::DismissFollowUp { rows: rows() },
        Command::Undo { group: None },
        Command::RetryChange { id: 5 },
        Command::DiscardChange { id: 5 },
    ] {
        let written = serde_json::to_value(&command).unwrap();
        assert_eq!(written["command"], json!(command.word()));
        assert_eq!(command.rows().is_some(), written.get("rows").is_some(), "{written}");
    }
}

#[test]
fn a_command_that_names_no_mail_or_says_what_it_doesnt_know_is_not_read() {
    let rows = json!([row_json(7, 70)]);
    let copy = json!({"key": 7, "folder": "INBOX", "uid": 70});
    let archive = |rows: Value| json!({"command": "file", "verb": "archive", "rows": rows});
    for line in [
        json!({"command": "file", "verb": "move", "rows": rows}),
        json!({"command": "file", "verb": "archive"}),
        archive(json!([{"copy": {"key": 7, "folder": "INBOX"}}])),
        archive(json!([{"copy": {"key": "7", "folder": "INBOX", "uid": 70}}])),
        archive(json!([{"copy": copy, "conversation": {"thread_id": "t1"}}])),
        // A name left over or misspelt is refused, never taken to mean less.
        archive(json!([copy])),
        archive(json!([{"copy": copy, "whole": true}])),
        archive(json!([{"copy": {"key": 7, "folder": "INBOX", "uid": 70, "account": "ada@example.test"}}])),
        json!({"command": "file", "verb": "archive", "rows": rows, "undo_group": "g1"}),
        json!({"command": "undo", "undo_group": "g1"}),
        json!({"command": "flag", "rows": rows, "flag": "deleted", "on": true}),
        json!({"command": "flag", "rows": rows, "flag": "seen"}),
        json!({"command": "snooze", "rows": rows}),
        json!({"command": "snooze", "rows": rows, "when": {"preset": "someday"}}),
        json!({"command": "snooze", "rows": rows, "when": {"preset": "tomorrow", "until": 1_793_692_800}}),
        json!({"command": "snooze", "rows": rows, "preset": "tomorrow"}),
        json!({"command": "mute"}),
        json!({"command": "retry_change", "id": "x"}),
        json!({"command": "expunge", "rows": rows}),
        json!({"rows": rows}),
    ] {
        assert!(serde_json::from_value::<Command>(line.clone()).is_err(), "{line}");
    }
}

#[test]
fn an_answer_leaves_out_what_it_has_nothing_to_say_of() {
    let filed = CommandDone { count: 2, filed: vec![copy(7, 70), copy(8, 80)], ..CommandDone::default() };
    assert_eq!(
        serde_json::to_value(&filed).unwrap(),
        json!({"count": 2, "failed": 0, "rows_failed": 0, "partial": false,
               "filed": [{"key": 7, "folder": "INBOX", "uid": 70}, {"key": 8, "folder": "INBOX", "uid": 80}],
               "waiting_for_full_run": 0})
    );
    let hidden = CommandDone {
        count: 1,
        undo_group: Some("g1".to_owned()),
        until: Some(1_793_692_800),
        ..CommandDone::default()
    };
    let said = serde_json::to_value(&hidden).unwrap();
    assert_eq!((&said["undo_group"], &said["until"]), (&json!("g1"), &json!(1_793_692_800)));
    let undone = CommandDone { count: 2, undone: Some("Archived".to_owned()), ..CommandDone::default() };
    assert_eq!(serde_json::to_value(&undone).unwrap()["undone"], json!("Archived"));
}
