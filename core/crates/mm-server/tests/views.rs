//! The lists a client holds as views (`mm_server::views`), over mail synced from an IMAP server on loopback: how many
//! an app holds and which goes, what a list refuses, and one row alone as its folder lists it. What each list holds and
//! what a view sends as it scrolls and as mail changes are the served suites' (tests/api/test_http_views.py).

#![allow(clippy::unwrap_used)]

mod stand_in;

use mm_app::{
    CloseView, FindRow, HearChange, MOST_SHOWN, MailList, OpenList, OpenedList, RowsShown, ShowRows, SnoozePreset,
    SnoozeWhen,
};
use mm_kernel::errors::{Failure, Kind};
use mm_server::commands::run;
use mm_server::views::{HELD, find_row};
use stand_in::{ADA, World, note, world};

fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=3).map(|uid| (uid, note(uid))));
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w
}

const SHOWN: RowsShown = RowsShown { first: 0, count: 20 };

fn inboxes() -> MailList {
    MailList::Inboxes { grouped: false, only: None }
}

fn open(w: &World, list: MailList) -> Result<OpenedList, Failure> {
    w.app.views.open(&w.app, OpenList { list, keep: None, shown: SHOWN })
}

fn kind<T: std::fmt::Debug>(refused: Result<T, Failure>) -> Kind {
    match refused {
        Err(Failure::Problem(no)) => no.kind,
        other => panic!("{other:?}"),
    }
}

#[test]
fn past_the_most_an_app_holds_the_view_asked_for_longest_ago_goes() {
    let w = synced();
    let first = open(&w, inboxes()).unwrap().view;
    let second = open(&w, inboxes()).unwrap().view;
    for _ in 2..HELD {
        open(&w, inboxes()).unwrap();
    }
    // The first is still on a screen: it hears each change, though nobody scrolls it.
    w.app.views.hear(&w.app, HearChange { view: first, keep: None }).unwrap();
    open(&w, inboxes()).unwrap();
    assert!(w.app.views.show(ShowRows { view: first, shown: SHOWN }).is_ok());
    assert_eq!(kind(w.app.views.show(ShowRows { view: second, shown: SHOWN })), Kind::NotFound);
    w.app.views.close(CloseView { view: first }).unwrap();
    assert_eq!(kind(w.app.views.close(CloseView { view: first })), Kind::NotFound);
}

#[test]
fn a_list_refuses_an_account_with_no_name_and_more_rows_than_a_screen_shows() {
    let w = synced();
    let none = Some(String::new());
    for list in [
        MailList::Folder { account: String::new(), folder: "INBOX".to_owned(), grouped: false, only: None },
        MailList::Waiting { account: none.clone() },
        MailList::Search { q: "note".to_owned(), account: none, thread: None, lane: false },
    ] {
        assert_eq!(kind(open(&w, list.clone())), Kind::Refused, "{list:?}");
    }
    let tall = RowsShown { first: 0, count: MOST_SHOWN + 1 };
    assert_eq!(kind(w.app.views.open(&w.app, OpenList { list: inboxes(), keep: None, shown: tall })), Kind::Refused);
    let view = open(&w, inboxes()).unwrap().view;
    assert_eq!(kind(w.app.views.show(ShowRows { view, shown: tall })), Kind::Refused);
}

#[test]
fn one_message_is_the_row_its_folder_lists_by_its_uid_or_its_key() {
    let w = synced();
    let folder = MailList::Folder { account: ADA.to_owned(), folder: "INBOX".to_owned(), grouped: false, only: None };
    let listed = open(&w, folder).unwrap().batch.ranges[0].rows[1].clone();
    let find = |uid, key| find_row(&w.app, FindRow { account: ADA.to_owned(), folder: "INBOX".to_owned(), uid, key });
    assert_eq!(find(Some(listed.uid), None), Ok(listed.clone()));
    assert_eq!(find(None, Some(listed.key)), Ok(listed.clone()));
    assert_eq!(kind(find(None, None)), Kind::Refused, "neither names one");
    let rows = vec![w.row(ADA, "INBOX", u32::try_from(listed.uid).unwrap())];
    let when = SnoozeWhen::Preset(SnoozePreset::Tomorrow);
    run(&w.app, mm_app::Command::Snooze { rows, when }).unwrap();
    assert_eq!(kind(find(Some(listed.uid), None)), Kind::NotFound, "its folder doesn't list it until it wakes");
}
