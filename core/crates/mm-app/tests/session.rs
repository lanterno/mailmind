//! A mailbox that is only a store, as a shell meets its lists: a window in, the rows it lacks out.

#![allow(clippy::unwrap_used)]

use mm_app::{
    CloseView, DbKey, FolderSync, MOST_SHOWN, MailList, MailTab, MessageRow, OpenList, OpenedList, Refusal, RowsShown,
    Session, ShowRows, ViewBatch,
};
use mm_fixtures::{FIXTURE_KEY_HEX, FOLDER};
use mm_store::Store;

const INBOXES: MailList = MailList::Inboxes { grouped: false, only: None };

fn session(messages: u32) -> Session {
    let key = DbKey::from_hex(FIXTURE_KEY_HEX).unwrap();
    let mut store = Store::open_in_memory(&key).unwrap();
    store.create_list_tables().unwrap();
    store.add_messages(mm_fixtures::messages(messages, 7)).unwrap();
    Session::over(store)
}

/// `list` opened at its top.
fn open(session: &Session, list: MailList) -> Result<OpenedList, Refusal> {
    session.open_list(OpenList { list, keep: None, shown: RowsShown { first: 0, count: 20 } })
}

/// A shell with every account's Inbox open, of a mailbox of `messages`, and its first rows.
struct Shell {
    session: Session,
    opened: OpenedList,
}

impl Shell {
    fn of(messages: u32) -> Shell {
        let session = session(messages);
        let opened = open(&session, INBOXES).unwrap();
        Shell { session, opened }
    }

    /// Scrolled to `first`: what it was sent.
    fn at(&self, first: u32) -> Option<ViewBatch> {
        let shown = RowsShown { first, count: 20 };
        self.session.show_rows(ShowRows { view: self.opened.view, shown }).unwrap().batch
    }
}

fn rows(batch: &ViewBatch) -> &[MessageRow] {
    &batch.ranges[0].rows
}

#[test]
fn a_list_opens_with_its_first_rows_and_a_page_after_them() {
    let OpenedList { batch, sync, counts, .. } = Shell::of(300).opened;
    assert_eq!((batch.total, batch.held_first, batch.held_count), (300, 0, 100));
    assert_eq!((batch.ranges.len(), batch.ranges[0].first, rows(&batch).len()), (1, 0, 100));
    assert_eq!((sync, counts), (FolderSync::Done, None), "no server to read, and no tabs");
}

#[test]
fn rows_come_newest_first() {
    let batch = Shell::of(300).opened.batch;
    assert!(rows(&batch).windows(2).all(|pair| pair[0].date >= pair[1].date));
}

#[test]
fn a_scroll_inside_the_held_pages_sends_nothing() {
    let shell = Shell::of(300);
    assert_eq!(shell.at(10), None);
    assert_eq!(shell.at(29), None);
}

#[test]
fn crossing_a_page_sends_only_the_new_page() {
    let batch = Shell::of(300).at(50).unwrap();
    assert_eq!((batch.held_first, batch.held_count), (0, 150));
    assert_eq!((batch.ranges.len(), batch.ranges[0].first, rows(&batch).len()), (1, 100, 50));
}

#[test]
fn a_jump_sends_the_whole_new_window() {
    let batch = Shell::of(1000).at(700).unwrap();
    assert_eq!((batch.held_first, batch.held_count), (650, 150));
    assert_eq!((batch.ranges.len(), batch.ranges[0].first, rows(&batch).len()), (1, 650, 150));
}

#[test]
fn the_same_row_has_the_same_key_however_it_is_reached() {
    let shell = Shell::of(1000);
    shell.at(700);
    let back = shell.at(100).unwrap();
    assert_eq!(back.ranges[0].first, 50);
    assert_eq!(rows(&shell.opened.batch)[60].key, rows(&back)[10].key);
}

#[test]
fn an_empty_list_opens_with_no_rows() {
    let batch = Shell::of(0).opened.batch;
    assert_eq!((batch.total, batch.held_count), (0, 0));
    assert!(batch.ranges.is_empty());
}

#[test]
fn one_accounts_folder_lists_that_accounts_mail_alone() {
    let session = session(300);
    let of = |account: &str, folder: &str| MailList::Folder {
        account: account.to_owned(),
        folder: folder.to_owned(),
        grouped: false,
        only: None,
    };
    let mut listed = 0;
    for account in mm_fixtures::ACCOUNTS {
        let batch = open(&session, of(account, FOLDER)).unwrap().batch;
        assert!(rows(&batch).iter().all(|row| row.account == *account));
        listed += batch.total;
    }
    assert_eq!(listed, open(&session, INBOXES).unwrap().batch.total);
    assert_eq!(open(&session, of("nobody@example.test", FOLDER)).unwrap().batch.total, 0);
}

#[test]
fn a_list_made_by_what_a_person_did_with_their_mail_is_refused() {
    let session = session(10);
    for list in [
        MailList::Inboxes { grouped: true, only: None },
        MailList::Inboxes { grouped: false, only: Some(MailTab::Unread) },
        MailList::Snoozed { account: None },
        MailList::Search { q: "plan".to_owned(), account: None, thread: None, lane: false },
        MailList::NeedsYou {},
    ] {
        let refused = open(&session, list.clone()).err();
        assert!(matches!(refused, Some(Refusal::Invalid { .. })), "{list:?}: {refused:?}");
    }
}

#[test]
fn more_rows_than_a_shell_may_show_at_once_are_refused() {
    let shell = Shell::of(MOST_SHOWN + 100);
    let shown = RowsShown { first: 0, count: MOST_SHOWN + 1 };
    let refused = Err(Refusal::invalid("show fewer rows at once"));
    assert_eq!(shell.session.open_list(OpenList { list: INBOXES, keep: None, shown }), refused);
    let view = shell.opened.view;
    assert_eq!(shell.session.show_rows(ShowRows { view, shown }).map(|_| ()), refused.map(|_: OpenedList| ()));
    assert!(shell.session.show_rows(ShowRows { view, shown: RowsShown { first: 0, count: MOST_SHOWN } }).is_ok());
}

#[test]
fn a_view_let_go_is_not_there_and_another_shells_views_are_its_own() {
    let Shell { session, opened: OpenedList { view, .. } } = Shell::of(300);
    let again = open(&session, INBOXES).unwrap().view;
    assert_ne!(again, view);
    session.close_view(CloseView { view }).unwrap();
    let shown = RowsShown { first: 0, count: 20 };
    let gone = Some(Refusal::not_found("this view"));
    assert_eq!(session.show_rows(ShowRows { view, shown }).err(), gone);
    assert_eq!(session.close_view(CloseView { view }).err(), gone);
    assert_eq!(session.clone().show_rows(ShowRows { view: again, shown }).err(), gone);
    assert!(session.show_rows(ShowRows { view: again, shown }).is_ok());
}

#[test]
fn the_sender_is_the_name_when_there_is_one() {
    let batch = Shell::of(50).opened.batch;
    assert!(rows(&batch).iter().all(|row| !row.sender.contains('@') && row.sender.contains(' ')));
}

#[test]
fn a_row_names_the_copy_it_is_and_leaves_how_long_ago_to_its_shell() {
    let batch = Shell::of(50).opened.batch;
    let fixture: Vec<_> = mm_fixtures::messages(50, 7).collect();
    for row in rows(&batch) {
        let made = fixture.iter().find(|m| m.account == row.account && m.uid == row.uid).expect("a fixture message");
        assert_eq!((row.folder.as_str(), row.sender_address.as_str()), (FOLDER, made.from_addr.as_str()));
        assert_eq!(
            (row.count, row.thread_count, row.when.as_str()),
            (1, 1, ""),
            "one copy, its date the shell's to say"
        );
        assert!(!row.needs_you && row.action.is_empty() && row.bucket.is_none(), "no verdict on a fixture");
    }
}

#[test]
fn a_wrong_key_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    mm_fixtures::build(&path, &DbKey::from_hex(FIXTURE_KEY_HEX).unwrap(), 10, 7).unwrap();
    assert_eq!(Session::open(&path, &DbKey::from_bytes([7; 32])).err(), Some(Refusal::KeyDoesNotFit));
}
