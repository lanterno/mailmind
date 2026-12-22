use super::*;

/// A copy as a folder's list reads it: its columns by name, as `mm_store::Store::rows` gives them.
fn copy(columns: serde_json::Value) -> Row {
    let mut row: Row = serde_json::from_value(serde_json::json!({
        "pk": 9, "message_key": 41, "uid": 7, "account": "ada@example.test", "folder": "INBOX",
        "from_addr": " bo@example.test ", "from_name": "  Bo Example ", "recipients": null, "subject": "Plan",
        "date_iso": "2026-11-01T00:00:00+00:00", "ts": 1_793_491_200, "snippet": "one\n two", "seen": 1, "flagged": 0,
        "has_attach": 0, "is_junk": 0, "bucket": null, "thread_id": "t1", "importance": null, "summary": null,
        "action": null, "category": null,
    }))
    .unwrap();
    if let serde_json::Value::Object(more) = columns {
        row.extend(more);
    }
    row
}

#[test]
fn a_row_is_the_copy_it_is_with_its_senders_name_or_else_their_address() {
    let row = MessageRow::listed(&copy(serde_json::json!({})), false, "9h ago".into()).unwrap();
    assert_eq!(row.key, MessageKey(41));
    assert_eq!((row.account.as_str(), row.folder.as_str(), row.uid), ("ada@example.test", "INBOX", 7));
    assert_eq!((row.sender.as_str(), row.sender_address.as_str()), ("Bo Example", "bo@example.test"));
    assert_eq!((row.subject.as_str(), row.snippet.as_str(), row.date), ("Plan", "one two", 1_793_491_200));
    assert_eq!((row.when.as_str(), row.thread.as_str(), row.count, row.thread_count), ("9h ago", "t1", 1, 1));
    assert!(!row.unread && !row.flagged && !row.attachment && !row.junk);
    assert_eq!(row.bucket, None);
    let nameless = MessageRow::listed(&copy(serde_json::json!({"from_name": " "})), false, String::new()).unwrap();
    assert_eq!(nameless.sender, "bo@example.test");
}

#[test]
fn a_row_names_the_first_people_it_went_to_and_counts_the_rest() {
    let recipients = "Lin Example <lin@example.test>, cy@example.test, Di <di@example.test>, ed@example.test";
    let row = MessageRow::listed(&copy(serde_json::json!({"recipients": recipients})), false, String::new()).unwrap();
    let lin = Addressee { name: Some("Lin Example".into()), address: "lin@example.test".into() };
    let cy = Addressee { name: None, address: "cy@example.test".into() };
    assert_eq!((row.sent_to, row.sent_to_more), (vec![lin, cy], 2));
}

#[test]
fn a_row_says_what_the_verdict_on_it_asks_as_a_folders_list_does() {
    let asked = serde_json::json!({"importance": 4, "category": "action-needed", "action": " Reply by Friday ",
                                   "summary": "s".repeat(400), "bucket": "PERSONAL"});
    let row = MessageRow::listed(&copy(asked.clone()), false, String::new()).unwrap();
    assert!(row.needs_you && row.reply_worthy);
    assert_eq!(
        (row.action.as_str(), row.summary.chars().count()),
        ("Reply by Friday", mm_mailbox::listing::SUMMARY_CHARS)
    );
    assert_eq!(row.bucket.as_deref(), Some("PERSONAL"));
    let mut junk = asked;
    junk["is_junk"] = 1.into();
    let row = MessageRow::listed(&copy(junk), false, String::new()).unwrap();
    assert!(row.junk && !row.needs_you && !row.reply_worthy, "junk asks nothing, whatever the AI said of it");
}

#[test]
fn a_conversations_row_is_its_latest_message_with_what_all_of_it_adds_up_to() {
    let sums =
        serde_json::json!({"seen": 1, "cnt": 3, "thread_count": 5, "unread": 1, "any_flagged": 1, "any_attach": 1});
    let row = MessageRow::listed(&copy(sums), true, String::new()).unwrap();
    assert!(row.unread && row.flagged && row.attachment, "any of it unread, flagged or with a file");
    assert_eq!((row.count, row.thread_count), (3, 5));
    let none_elsewhere =
        serde_json::json!({"cnt": 2, "thread_count": null, "unread": 0, "any_flagged": 0, "any_attach": 0});
    let row = MessageRow::listed(&copy(none_elsewhere), true, String::new()).unwrap();
    assert!(!row.unread && !row.flagged && !row.attachment);
    assert_eq!((row.count, row.thread_count), (2, 2));
}

#[test]
fn a_row_stands_for_its_whole_conversation_but_in_a_flat_list_alone_in_it_or_of_drafts() {
    let whole = |grouped, more: serde_json::Value| {
        let mut sums = serde_json::json!({"cnt": 2, "unread": 0, "any_flagged": 0, "any_attach": 0, "all_drafts": 0});
        sums.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        MessageRow::listed(&copy(sums), grouped, String::new()).unwrap().whole
    };
    assert!(whole(true, serde_json::json!({})));
    assert!(!whole(false, serde_json::json!({})), "a list of messages, one a row");
    assert!(!whole(true, serde_json::json!({"cnt": 1})), "the only message of it here");
    assert!(!whole(true, serde_json::json!({"thread_id": null})), "in no conversation");
    assert!(!whole(true, serde_json::json!({"folder": "Brouillons", "all_drafts": 1})), "each draft is a letter");
    assert!(!whole(true, serde_json::json!({"folder": "Drafts"})), "whose server marks none of them a draft");
}

#[test]
fn a_copy_with_no_key_is_refused() {
    assert!(MessageRow::listed(&copy(serde_json::json!({"message_key": null})), false, String::new()).is_err());
}

#[test]
fn a_snippet_folds_whitespace_and_stops_at_its_length() {
    assert_eq!(snippet("  one\n\ttwo   three "), "one two three");
    let long = "é".repeat(400);
    assert_eq!(snippet(&long).chars().count(), SNIPPET_CHARS);
}

#[test]
fn a_search_result_is_the_row_a_folders_list_shows_of_the_same_copy_standing_for_itself() {
    let found = Found {
        pk: 9,
        key: Some(41),
        uid: 7,
        account: "ada@example.test".into(),
        folder: "INBOX".into(),
        from_addr: Some(" bo@example.test ".into()),
        from_name: Some("  Bo Example ".into()),
        recipients: Some("Lin Example <lin@example.test>".into()),
        subject: Some("Plan".into()),
        date_iso: Some("2026-11-01T00:00:00+00:00".into()),
        ts: Some(1_793_491_200),
        snippet: Some("one\n two".into()),
        seen: false,
        flagged: true,
        has_attach: true,
        is_junk: false,
        bucket: Some("PERSONAL".into()),
        thread_id: Some("t1".into()),
        importance: Some(4),
        category: Some("action-needed".into()),
        action: Some(" Reply by Friday ".into()),
    };
    let row = MessageRow::found(&found, "9h ago".into()).unwrap();
    let columns = serde_json::json!({
        "recipients": "Lin Example <lin@example.test>", "seen": 0, "flagged": 1, "has_attach": 1,
        "bucket": "PERSONAL", "importance": 4, "category": "action-needed", "action": " Reply by Friday ",
    });
    let listed = MessageRow::listed(&copy(columns), false, "9h ago".into()).unwrap();
    assert_eq!(row, listed);
    assert_eq!((row.count, row.thread_count, row.summary.as_str()), (1, 1, ""), "a result says nothing of either");
    assert!(MessageRow::found(&Found { key: None, ..found }, String::new()).is_err(), "a copy with no key is refused");
}
