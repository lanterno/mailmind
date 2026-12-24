//! The lists as JSON: the shape a shell names each in and is answered in.

#![allow(clippy::unwrap_used)]

use mm_app::{
    CloseView, FindRow, FolderSync, HearChange, LeftOut, MailConversation, MailLane, MailList, MailTab, MessageCopy,
    MessageKey, OpenList, OpenedList, RowName, RowsShown, ShowRows, TabCounts, ViewAnswer, ViewBatch,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// `value` written as JSON is `written`, and `written` reads back as `value`.
fn both_ways<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: T, written: Value) {
    assert_eq!(serde_json::to_value(&value).unwrap(), written);
    assert_eq!(serde_json::from_value::<T>(written).unwrap(), value);
}

fn ada() -> String {
    "ada@example.test".to_owned()
}

#[test]
fn each_list_says_what_it_is_and_what_names_it() {
    both_ways(
        MailList::Folder { account: ada(), folder: "INBOX".to_owned(), grouped: true, only: Some(MailTab::NeedsYou) },
        json!({"kind": "folder", "account": "ada@example.test", "folder": "INBOX", "grouped": true, "only": "needs_you"}),
    );
    both_ways(MailList::Inboxes { grouped: false, only: None }, json!({"kind": "inboxes", "grouped": false}));
    both_ways(MailList::Snoozed { account: None }, json!({"kind": "snoozed"}));
    both_ways(MailList::Muted { account: Some(ada()) }, json!({"kind": "muted", "account": "ada@example.test"}));
    both_ways(MailList::Waiting { account: None }, json!({"kind": "waiting"}));
    both_ways(MailList::ReplyLater { account: None }, json!({"kind": "reply_later"}));
    both_ways(
        MailList::Search { q: "from:bo".to_owned(), account: Some(ada()), thread: Some("t1".to_owned()), lane: None },
        json!({"kind": "search", "q": "from:bo", "account": "ada@example.test", "thread": "t1"}),
    );
    for (lane, name) in [(MailLane::Feed, "feed"), (MailLane::Papertrail, "papertrail")] {
        both_ways(
            MailList::Search { q: "is:receipt".to_owned(), account: None, thread: None, lane: Some(lane) },
            json!({"kind": "search", "q": "is:receipt", "lane": name}),
        );
    }
    both_ways(MailList::NeedsYou {}, json!({"kind": "needs_you"}));
    both_ways(MailList::SafeToFile {}, json!({"kind": "safe_to_file"}));
    both_ways(MailList::Topic { label: "Invoices".to_owned() }, json!({"kind": "topic", "label": "Invoices"}));
}

/// A copy the reader has open, and the same open as a conversation.
fn open_copy() -> RowName {
    RowName { copy: MessageCopy { key: MessageKey(7), folder: "INBOX".to_owned(), uid: 70 }, conversation: None }
}

fn open_conversation() -> RowName {
    let conversation = MailConversation { account: ada(), thread_id: "t1".to_owned() };
    RowName { conversation: Some(conversation), ..open_copy() }
}

fn copy_json() -> Value {
    json!({"copy": {"key": 7, "folder": "INBOX", "uid": 70}})
}

#[test]
fn a_view_is_opened_shown_told_of_a_change_and_let_go() {
    let shown = RowsShown { first: 0, count: 50 };
    both_ways(
        OpenList {
            list: MailList::Inboxes { grouped: true, only: Some(MailTab::Unread) },
            keep: Some(open_conversation()),
            shown,
        },
        json!({"list": {"kind": "inboxes", "grouped": true, "only": "unread"},
               "keep": {"copy": {"key": 7, "folder": "INBOX", "uid": 70},
                        "conversation": {"account": "ada@example.test", "thread_id": "t1"}},
               "shown": {"first": 0, "count": 50}}),
    );
    both_ways(
        OpenList { list: MailList::NeedsYou {}, keep: None, shown },
        json!({"list": {"kind": "needs_you"}, "shown": {"first": 0, "count": 50}}),
    );
    both_ways(ShowRows { view: 3, shown }, json!({"view": 3, "shown": {"first": 0, "count": 50}}));
    both_ways(HearChange { view: 3, keep: Some(open_copy()) }, json!({"view": 3, "keep": copy_json()}));
    both_ways(HearChange { view: 3, keep: None }, json!({"view": 3}));
    both_ways(CloseView { view: 3 }, json!({"view": 3}));
}

#[test]
fn one_row_is_found_by_its_uid_or_its_key() {
    let of = |uid, key| FindRow { account: ada(), folder: "INBOX".to_owned(), uid, key };
    both_ways(of(Some(70), None), json!({"account": "ada@example.test", "folder": "INBOX", "uid": 70}));
    both_ways(of(None, Some(MessageKey(7))), json!({"account": "ada@example.test", "folder": "INBOX", "key": 7}));
}

#[test]
fn an_opening_that_names_no_list_or_no_rows_or_says_what_it_doesnt_know_is_not_read() {
    let shown = json!({"first": 0, "count": 50});
    let inboxes = json!({"kind": "inboxes"});
    for line in [
        json!({"shown": shown}),
        json!({"list": {"kind": "outbox"}, "shown": shown}),
        json!({"list": {"kind": "folder", "folder": "INBOX"}, "shown": shown}),
        json!({"list": {"kind": "folder", "account": 5, "folder": "INBOX"}, "shown": shown}),
        json!({"list": {"kind": "inboxes", "only": "starred"}, "shown": shown}),
        json!({"list": {"kind": "inboxes", "scope": "all"}, "shown": shown}),
        json!({"list": {"kind": "search", "q": "bo", "acount": "ada@example.test"}, "shown": shown}),
        json!({"list": {"kind": "needs_you", "account": "ada@example.test"}, "shown": shown}),
        json!({"list": inboxes}),
        json!({"list": inboxes, "shown": {"first": 0}}),
        json!({"list": inboxes, "shown": {"first": -1, "count": 50}}),
        json!({"list": inboxes, "shown": shown, "first": 0}),
        json!({"list": inboxes, "shown": shown, "keep": {"key": 7, "folder": "INBOX", "uid": 70}}),
        json!({"list": inboxes, "shown": shown,
               "keep": {"copy": {"key": 7, "folder": "INBOX", "uid": 70}, "conversation": {"thread_id": "t1"}}}),
    ] {
        assert!(serde_json::from_value::<OpenList>(line.clone()).is_err(), "{line}");
    }
}

/// What a shell goes by to take a row snoozed or muted off a list at once.
#[test]
fn a_list_says_whether_it_holds_none_of_what_is_put_aside() {
    let of = |list: Value| {
        let LeftOut { snoozed, muted } = serde_json::from_value::<MailList>(list).unwrap().leaves_out();
        (snoozed, muted)
    };
    for list in [
        json!({"kind": "folder", "account": "ada@example.test", "folder": "Archive"}),
        json!({"kind": "inboxes", "grouped": true, "only": "unread"}),
        json!({"kind": "needs_you"}),
        json!({"kind": "safe_to_file"}),
        json!({"kind": "topic", "label": "Travel"}),
    ] {
        assert_eq!(of(list.clone()), (true, true), "{list}");
    }
    for (list, muted) in [("snoozed", false), ("muted", false), ("waiting", true), ("reply_later", true)] {
        assert_eq!(of(json!({"kind": list})), (false, muted), "{list}");
    }
    for (q, snoozed) in [("from:lin", true), ("is:snoozed", false), ("from:lin -is:snoozed", true)] {
        assert_eq!(of(json!({"kind": "search", "q": q})), (snoozed, false), "{q}");
    }
}

#[test]
fn an_answer_says_the_tabs_counts_only_where_the_list_has_tabs() {
    let empty = ViewBatch { total: 0, held_first: 0, held_count: 0, ranges: Vec::new(), moved: None };
    let batch = json!({"total": 0, "held_first": 0, "held_count": 0, "ranges": []});
    both_ways(
        OpenedList {
            view: 3,
            batch: empty.clone(),
            sync: FolderSync::CatchingUp,
            counts: None,
            leaves_out: LeftOut { snoozed: true, muted: false },
        },
        json!({"view": 3, "batch": batch, "sync": "catching_up", "leaves_out": {"snoozed": true, "muted": false}}),
    );
    both_ways(
        ViewAnswer { batch: Some(empty), counts: Some(TabCounts { everything: 3, needs_you: 1, unread: 2 }) },
        json!({"batch": batch, "counts": {"everything": 3, "needs_you": 1, "unread": 2}}),
    );
    both_ways(ViewAnswer::default(), json!({"batch": null}));
}
