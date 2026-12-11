//! A list a program binds itself, as the server's are: rows of its own kind from a source of its own, each window
//! served before `set_visible` returns; and told it changed, sending only what moved.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use mm_app::{ListView, Moved, Refusal, RowRange, RowSource, ViewBatch, ViewObserver};

/// Every window a view asked its source for.
type Asked = Arc<Mutex<Vec<(u32, u32)>>>;

/// Rows named by their place, and every window the view asked for.
#[derive(Default)]
struct Numbered {
    asked: Asked,
    refuse: bool,
}

impl RowSource<String> for Numbered {
    fn rows(&self, start: u32, end: u32) -> Result<Vec<String>, Refusal> {
        self.asked.lock().unwrap().push((start, end));
        if self.refuse {
            return Err(Refusal::storage("the rows could not be read"));
        }
        Ok((start..end).map(|n| format!("row {n}")).collect())
    }
}

#[derive(Default)]
struct Shell {
    batches: Mutex<Vec<ViewBatch<String>>>,
    refusals: Mutex<Vec<Refusal>>,
}

impl ViewObserver<String> for Shell {
    fn on_batch(&self, batch: ViewBatch<String>) {
        self.batches.lock().unwrap().push(batch);
    }

    fn on_refusal(&self, refusal: Refusal) {
        self.refusals.lock().unwrap().push(refusal);
    }
}

fn open(total: u32, refuse: bool) -> (Arc<ListView<String>>, Arc<Shell>, Asked) {
    let asked = Asked::default();
    let shell = Arc::new(Shell::default());
    let source = Numbered { asked: asked.clone(), refuse };
    (ListView::serving(total, Box::new(source), shell.clone()), shell, asked)
}

#[test]
fn a_window_is_served_before_set_visible_returns() {
    let (list, shell, _) = open(300, false);
    assert_eq!(list.total(), 300);
    list.set_visible(0, 20);
    let batches = shell.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!((batches[0].total, batches[0].held_first, batches[0].held_count), (300, 0, 100));
    assert_eq!(batches[0].ranges[0].rows[0], "row 0");
    assert_eq!(batches[0].ranges[0].rows[99], "row 99");
}

#[test]
fn the_source_is_asked_only_for_what_the_shell_lacks() {
    let (list, shell, asked) = open(1000, false);
    list.set_visible(0, 20);
    list.set_visible(10, 20);
    list.set_visible(50, 20);
    list.set_visible(700, 20);
    assert_eq!(*asked.lock().unwrap(), vec![(0, 100), (100, 150), (650, 800)]);
    let batches = shell.batches.lock().unwrap();
    assert_eq!(batches.len(), 3, "a scroll inside the held pages sends nothing");
    assert_eq!(batches[1].ranges[0].first, 100);
    assert_eq!(batches[1].ranges[0].rows[0], "row 100");
}

#[test]
fn a_window_past_the_end_is_held_to_the_total() {
    let (list, shell, asked) = open(120, false);
    list.set_visible(100, 200);
    assert_eq!(*asked.lock().unwrap(), vec![(50, 120)]);
    let batch = &shell.batches.lock().unwrap()[0];
    assert_eq!((batch.held_first, batch.held_count), (50, 70));
}

#[test]
fn an_empty_list_asks_its_source_for_nothing() {
    let (list, shell, asked) = open(0, false);
    list.set_visible(0, 20);
    assert!(asked.lock().unwrap().is_empty());
    let batch = &shell.batches.lock().unwrap()[0];
    assert_eq!((batch.total, batch.held_count), (0, 0));
}

#[test]
fn a_source_that_refuses_reaches_the_shell_as_a_refusal_and_holds_nothing() {
    let (list, shell, asked) = open(300, true);
    list.set_visible(0, 20);
    assert!(shell.batches.lock().unwrap().is_empty());
    assert_eq!(shell.refusals.lock().unwrap().len(), 1);
    list.set_visible(0, 20);
    assert_eq!(asked.lock().unwrap().len(), 2, "a refused window is asked for again");
}

/// A list's rows as they stand, which a test changes and tells the view of.
struct Standing(Vec<String>);

impl RowSource<String> for Standing {
    fn rows(&self, start: u32, end: u32) -> Result<Vec<String>, Refusal> {
        Ok(self.0[start as usize..end as usize].to_vec())
    }
}

fn notes(n: u32) -> Vec<String> {
    (0..n).map(|i| format!("note {i}")).collect()
}

/// A view of `rows`, its window from `first` shown.
fn shown(rows: Vec<String>, first: u32, count: u32) -> (Arc<ListView<String>>, Arc<Shell>) {
    let shell = Arc::new(Shell::default());
    let total = u32::try_from(rows.len()).unwrap();
    let list = ListView::serving(total, Box::new(Standing(rows)), shell.clone());
    list.set_visible(first, count);
    (list, shell)
}

fn changed(list: &ListView<String>, rows: Vec<String>) {
    list.changed(u32::try_from(rows.len()).unwrap(), Box::new(Standing(rows)));
}

fn last(shell: &Shell) -> ViewBatch<String> {
    shell.batches.lock().unwrap().last().cloned().unwrap()
}

fn moved(from: u32, to: u32, count: u32) -> Moved {
    Moved { from, to, count }
}

fn range(first: u32, rows: &[&str]) -> RowRange<String> {
    RowRange { first, rows: rows.iter().map(|r| (*r).to_owned()).collect() }
}

#[test]
fn mail_that_lands_on_top_moves_the_rows_held_down_and_sends_only_itself() {
    let (list, shell) = shown(notes(300), 0, 20);
    let mut now = notes(300);
    now.insert(0, "new".to_owned());
    changed(&list, now);
    let batch = last(&shell);
    assert_eq!((batch.total, batch.held_first, batch.held_count), (301, 0, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 1, 99)]), "the last row held falls out of the held pages");
    assert_eq!(batch.ranges, vec![range(0, &["new"])]);
    assert_eq!(list.total(), 301);
}

#[test]
fn a_row_that_leaves_lets_the_rows_below_it_move_up_and_the_next_fill_in() {
    let (list, shell) = shown(notes(300), 0, 20);
    let mut now = notes(300);
    now.remove(10);
    changed(&list, now);
    let batch = last(&shell);
    assert_eq!((batch.total, batch.held_count), (299, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 0, 10), moved(11, 10, 89)]));
    assert_eq!(batch.ranges, vec![range(99, &["note 100"])]);
}

#[test]
fn a_row_that_changed_where_it_stands_is_the_only_row_sent() {
    let (list, shell) = shown(notes(300), 120, 20);
    let mut now = notes(300);
    now[130] = "note 130, read".to_owned();
    changed(&list, now);
    let batch = last(&shell);
    assert_eq!((batch.held_first, batch.held_count), (50, 150));
    assert_eq!(batch.moved, Some(vec![moved(50, 50, 80), moved(131, 131, 69)]));
    assert_eq!(batch.ranges, vec![range(130, &["note 130, read"])]);
}

#[test]
fn a_row_moved_to_the_top_is_sent_as_moved_not_as_a_row() {
    let (list, shell) = shown(notes(300), 0, 20);
    let mut now = notes(300);
    let up = now.remove(40);
    now.insert(0, up);
    changed(&list, now);
    let batch = last(&shell);
    assert_eq!(batch.moved, Some(vec![moved(40, 0, 1), moved(0, 1, 40), moved(41, 41, 59)]));
    assert!(batch.ranges.is_empty(), "every row held is still held: none is sent");
}

#[test]
fn a_change_below_the_rows_held_says_only_the_lists_new_total() {
    let (list, shell) = shown(notes(300), 0, 20);
    let mut now = notes(300);
    now.truncate(250);
    changed(&list, now);
    let batch = last(&shell);
    assert_eq!((batch.total, batch.held_first, batch.held_count), (250, 0, 100));
    assert_eq!(batch.moved, Some(vec![moved(0, 0, 100)]));
    assert!(batch.ranges.is_empty());
}

#[test]
fn a_list_as_it_was_sends_nothing() {
    let (list, shell) = shown(notes(300), 60, 20);
    changed(&list, notes(300));
    assert_eq!(shell.batches.lock().unwrap().len(), 1, "only the first window's");
}

#[test]
fn a_list_changed_before_any_window_was_shown_sends_nothing_and_shows_the_list_as_it_is_now() {
    let shell = Arc::new(Shell::default());
    let list = ListView::serving(300, Box::new(Standing(notes(300))), shell.clone());
    changed(&list, notes(10));
    assert!(shell.batches.lock().unwrap().is_empty());
    list.set_visible(0, 20);
    let batch = last(&shell);
    assert_eq!((batch.total, batch.held_count, batch.moved), (10, 10, None));
}

#[test]
fn after_a_change_a_window_sends_only_what_the_shell_lacks_of_the_list_now() {
    let (list, shell) = shown(notes(300), 0, 20);
    let mut now = notes(300);
    now.insert(0, "new".to_owned());
    changed(&list, now);
    list.set_visible(50, 20);
    let batch = last(&shell);
    assert_eq!((batch.held_first, batch.held_count, batch.moved.clone()), (0, 150, None));
    assert_eq!(batch.ranges.len(), 1);
    assert_eq!((batch.ranges[0].first, batch.ranges[0].rows[0].as_str()), (100, "note 99"));
}

#[test]
fn a_change_whose_rows_cant_be_read_is_a_refusal_and_leaves_the_view_as_it_was() {
    let (list, shell) = shown(notes(300), 0, 20);
    list.changed(400, Box::new(Numbered { refuse: true, ..Numbered::default() }));
    assert_eq!(shell.refusals.lock().unwrap().len(), 1);
    assert_eq!(shell.batches.lock().unwrap().len(), 1);
    assert_eq!(list.total(), 300);
}
