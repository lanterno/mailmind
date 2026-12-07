//! A list a program binds itself, as the server's are: rows of its own kind from a source of its own, each window
//! served before `set_visible` returns.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use mm_app::{ListView, Refusal, RowSource, ViewBatch, ViewObserver};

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
