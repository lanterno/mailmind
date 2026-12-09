//! The commands as JSON: the shape a shell writes each in, read back as the command it is.

#![allow(clippy::unwrap_used)]

use mm_app::{Command, Copy, Filing, Flag, Marked, MessageKey, Preset, Snoozed, Until, When};
use serde_json::{Value, json};

fn copy(key: i64, uid: i64) -> Copy {
    Copy { key: MessageKey(key), folder: "INBOX".to_owned(), uid }
}

/// `command` written as JSON is `written`, and `written` reads back as `command`.
fn both_ways(command: Command, written: Value) {
    assert_eq!(serde_json::to_value(&command).unwrap(), written);
    assert_eq!(serde_json::from_value::<Command>(written).unwrap(), command);
}

#[test]
fn rows_filed_name_their_copies_and_whether_each_stands_for_its_conversation() {
    both_ways(
        Command::File {
            verb: Filing::Archive,
            rows: vec![Marked { copy: copy(7, 70), whole: true }, Marked { copy: copy(8, 80), whole: false }],
            undo_group: Some("ug-1".to_owned()),
        },
        json!({"command": "file", "verb": "archive", "undo_group": "ug-1", "rows": [
            {"key": 7, "folder": "INBOX", "uid": 70, "whole": true},
            {"key": 8, "folder": "INBOX", "uid": 80, "whole": false}]}),
    );
    both_ways(
        Command::Move {
            to: "Clients".to_owned(),
            rows: vec![Marked { copy: copy(7, 70), whole: false }],
            undo_group: None,
        },
        json!({"command": "move", "to": "Clients", "rows": [{"key": 7, "folder": "INBOX", "uid": 70, "whole": false}]}),
    );
}

#[test]
fn a_row_left_unsaid_is_its_own_message() {
    let read: Command = serde_json::from_value(
        json!({"command": "file", "verb": "junk", "rows": [{"key": 7, "folder": "INBOX", "uid": 70}]}),
    )
    .unwrap();
    assert_eq!(
        read,
        Command::File { verb: Filing::Junk, rows: vec![Marked { copy: copy(7, 70), whole: false }], undo_group: None }
    );
}

#[test]
fn a_mark_names_its_copy_beside_the_mark() {
    both_ways(
        Command::Flag { copy: copy(7, 70), flag: Flag::Seen, on: false },
        json!({"command": "flag", "key": 7, "folder": "INBOX", "uid": 70, "flag": "seen", "on": false}),
    );
}

#[test]
fn a_snooze_names_a_conversation_or_copies_and_a_preset_or_a_time() {
    both_ways(
        Command::Snooze {
            about: Snoozed::Thread { account: "ada@example.test".to_owned(), thread_id: "t-1".to_owned() },
            when: When::Preset(Preset::NextWeek),
            undo_group: None,
        },
        json!({"command": "snooze", "account": "ada@example.test", "thread_id": "t-1", "preset": "next_week"}),
    );
    both_ways(
        Command::Snooze {
            about: Snoozed::Copies { copies: vec![copy(7, 70)] },
            when: When::Until(Until::Seconds(1_793_692_800)),
            undo_group: Some("ug-2".to_owned()),
        },
        json!({"command": "snooze", "copies": [{"key": 7, "folder": "INBOX", "uid": 70}], "until": 1_793_692_800,
               "undo_group": "ug-2"}),
    );
    both_ways(
        Command::Snooze {
            about: Snoozed::Copies { copies: vec![copy(7, 70)] },
            when: When::Until(Until::Text("2026-11-03T08:00:00".to_owned())),
            undo_group: None,
        },
        json!({"command": "snooze", "copies": [{"key": 7, "folder": "INBOX", "uid": 70}],
               "until": "2026-11-03T08:00:00"}),
    );
    both_ways(
        Command::Unsnooze { about: Snoozed::Copies { copies: vec![copy(7, 70)] } },
        json!({"command": "unsnooze", "copies": [{"key": 7, "folder": "INBOX", "uid": 70}]}),
    );
}

#[test]
fn a_command_that_names_no_mail_or_a_word_outside_its_set_is_not_read() {
    for line in [
        json!({"command": "file", "verb": "move", "rows": []}),
        json!({"command": "flag", "key": 7, "folder": "INBOX", "uid": 70, "flag": "deleted", "on": true}),
        json!({"command": "flag", "key": 7, "folder": "INBOX", "flag": "seen", "on": true}),
        json!({"command": "snooze", "preset": "tomorrow"}),
        json!({"command": "snooze", "copies": [], "preset": "someday"}),
        json!({"command": "expunge"}),
    ] {
        assert!(serde_json::from_value::<Command>(line.clone()).is_err(), "{line}");
    }
}
