//! A list held as a view, over rows of a test's own: its windows, and the list changing under it.

#![allow(clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use mm_app::{ListView, Moved, RowRange, RowSource, RowsShown, ViewBatch};

/// Why a test's rows couldn't be read.
#[derive(Debug, PartialEq, Eq)]
struct Unread;

/// A list's rows as they stand, every run of them the view asked for, and whether they can't be read now.
#[derive(Clone, Default)]
struct Rows {
    listed: Vec<String>,
    asked: Rc<RefCell<Vec<(u32, u32)>>>,
    unread: Rc<Cell<bool>>,
}

impl RowSource for Rows {
    type Row = String;
    type Refused = Unread;

    fn rows(&self, start: u32, end: u32) -> Result<Vec<String>, Unread> {
        self.asked.borrow_mut().push((start, end));
        if self.unread.get() { Err(Unread) } else { Ok(self.listed[start as usize..end as usize].to_vec()) }
    }
}

fn notes(n: u32) -> Vec<String> {
    (0..n).map(|i| format!("note {i}")).collect()
}

fn list(listed: Vec<String>) -> (u32, Rows) {
    (u32::try_from(listed.len()).unwrap(), Rows { listed, ..Rows::default() })
}

fn at(first: u32, count: u32) -> RowsShown {
    RowsShown { first, count }
}

/// A view of `n` notes, opened with `shown` on the screen.
fn opened(n: u32, shown: RowsShown) -> (ListView<Rows>, ViewBatch<String>) {
    let (total, rows) = list(notes(n));
    ListView::open(total, rows, shown).unwrap()
}

/// What the view sends as its list becomes `now`.
fn changed(view: &mut ListView<Rows>, now: Vec<String>) -> Option<ViewBatch<String>> {
    let (total, rows) = list(now);
    view.changed(total, rows).unwrap()
}

fn moved(from: u32, to: u32, count: u32) -> Moved {
    Moved { from, to, count }
}

fn range(first: u32, rows: &[&str]) -> RowRange<String> {
    RowRange { first, rows: rows.iter().map(|r| (*r).to_owned()).collect() }
}

#[test]
fn a_view_opens_with_the_rows_shown_and_a_page_after_them() {
    let (_, batch) = opened(300, at(0, 20));
    assert_eq!((batch.total, batch.held_first, batch.held_count, batch.moved), (300, 0, 100, None));
    assert_eq!((batch.ranges[0].rows[0].as_str(), batch.ranges[0].rows[99].as_str()), ("note 0", "note 99"));
}

#[test]
fn its_source_is_asked_only_for_what_the_shell_lacks() {
    let (mut view, _) = opened(1000, at(0, 20));
    assert_eq!(view.show(at(10, 20)).unwrap(), None, "a scroll inside the held pages sends nothing");
    let next = view.show(at(50, 20)).unwrap().unwrap();
    assert_eq!((next.ranges[0].first, next.ranges[0].rows[0].as_str()), (100, "note 100"));
    view.show(at(700, 20)).unwrap();
    assert_eq!(*view.source().asked.borrow(), vec![(0, 100), (100, 150), (650, 800)]);
}

#[test]
fn a_window_past_the_end_is_held_to_the_total() {
    let (view, batch) = opened(120, at(100, 200));
    assert_eq!(*view.source().asked.borrow(), vec![(50, 120)]);
    assert_eq!((batch.held_first, batch.held_count), (50, 70));
}

#[test]
fn an_empty_list_asks_its_source_for_nothing() {
    let (view, batch) = opened(0, at(0, 20));
    assert!(view.source().asked.borrow().is_empty());
    assert_eq!((batch.total, batch.held_count), (0, 0));
}

#[test]
fn a_list_whose_rows_cant_be_read_opens_no_view() {
    let (total, rows) = list(notes(300));
    rows.unread.set(true);
    assert_eq!(ListView::open(total, rows, at(0, 20)).err(), Some(Unread));
}

#[test]
fn a_window_that_couldnt_be_read_is_asked_for_again() {
    let (mut view, _) = opened(300, at(0, 20));
    view.source().unread.set(true);
    assert_eq!(view.show(at(200, 20)), Err(Unread));
    view.source().unread.set(false);
    let batch = view.show(at(200, 20)).unwrap().unwrap();
    assert_eq!((batch.held_first, batch.held_count, batch.ranges[0].rows.len()), (150, 150, 150));
}

#[test]
fn mail_that_lands_on_top_moves_the_rows_held_down_and_sends_only_itself() {
    let (mut view, _) = opened(300, at(0, 20));
    let mut now = notes(300);
    now.insert(0, "new".to_owned());
    let batch = changed(&mut view, now).unwrap();
    assert_eq!((batch.total, batch.held_first, batch.held_count), (301, 0, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 1, 99)]), "the last row held falls out of the held pages");
    assert_eq!(batch.ranges, vec![range(0, &["new"])]);
}

#[test]
fn a_row_that_leaves_lets_the_rows_below_it_move_up_and_the_next_fill_in() {
    let (mut view, _) = opened(300, at(0, 20));
    let mut now = notes(300);
    now.remove(10);
    let batch = changed(&mut view, now).unwrap();
    assert_eq!((batch.total, batch.held_count), (299, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 0, 10), moved(11, 10, 89)]));
    assert_eq!(batch.ranges, vec![range(99, &["note 100"])]);
}

#[test]
fn a_row_that_changed_where_it_stands_is_the_only_row_sent() {
    let (mut view, _) = opened(300, at(120, 20));
    let mut now = notes(300);
    now[130] = "note 130, read".to_owned();
    let batch = changed(&mut view, now).unwrap();
    assert_eq!((batch.held_first, batch.held_count), (50, 150));
    assert_eq!(batch.moved, Some(vec![moved(50, 50, 80), moved(131, 131, 69)]));
    assert_eq!(batch.ranges, vec![range(130, &["note 130, read"])]);
}

#[test]
fn a_row_moved_to_the_top_is_sent_as_moved_not_as_a_row() {
    let (mut view, _) = opened(300, at(0, 20));
    let mut now = notes(300);
    let up = now.remove(40);
    now.insert(0, up);
    let batch = changed(&mut view, now).unwrap();
    assert_eq!(batch.moved, Some(vec![moved(40, 0, 1), moved(0, 1, 40), moved(41, 41, 59)]));
    assert!(batch.ranges.is_empty(), "every row held is still held: none is sent");
}

#[test]
fn a_change_below_the_rows_held_says_only_the_lists_new_total() {
    let (mut view, _) = opened(300, at(0, 20));
    let mut now = notes(300);
    now.truncate(250);
    let batch = changed(&mut view, now).unwrap();
    assert_eq!((batch.total, batch.held_first, batch.held_count), (250, 0, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 0, 100)]));
    assert!(batch.ranges.is_empty());
}

#[test]
fn a_list_as_it_was_sends_nothing() {
    let (mut view, _) = opened(300, at(60, 20));
    assert_eq!(changed(&mut view, notes(300)), None);
}

#[test]
fn a_list_that_empties_and_fills_again_lets_go_of_every_row_and_sends_the_new_ones() {
    let (mut view, _) = opened(3, at(0, 20));
    let empty = changed(&mut view, Vec::new()).unwrap();
    assert_eq!((empty.total, empty.held_count, empty.moved, empty.ranges.len()), (0, 0, Some(Vec::new()), 0));
    let full = changed(&mut view, notes(2)).unwrap();
    assert_eq!((full.total, full.held_count), (2, 2));
    assert_eq!(full.ranges, vec![range(0, &["note 0", "note 1"])]);
}

#[test]
fn after_a_change_a_window_sends_only_what_the_shell_lacks_of_the_list_now() {
    let (mut view, _) = opened(300, at(0, 20));
    let mut now = notes(300);
    now.insert(0, "new".to_owned());
    changed(&mut view, now);
    let batch = view.show(at(50, 20)).unwrap().unwrap();
    assert_eq!((batch.held_first, batch.held_count, batch.moved.clone()), (0, 150, None));
    assert_eq!(batch.ranges.len(), 1);
    assert_eq!((batch.ranges[0].first, batch.ranges[0].rows[0].as_str()), (100, "note 99"));
}

#[test]
fn a_change_whose_rows_cant_be_read_leaves_the_view_as_it_was() {
    let (mut view, _) = opened(300, at(0, 20));
    let (total, now) = list(notes(400));
    now.unread.set(true);
    assert_eq!(view.changed(total, now), Err(Unread));
    assert_eq!(changed(&mut view, notes(300)), None, "what the shell holds is still what it held");
}
