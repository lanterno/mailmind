//! The page's lists held as the core's views (#90): `mm_app::ListView` over the Mailbox's lists, a window at a time.
//!
//! The page opens a list (`/api/view/open`), says which of its rows it shows (`/api/view/visible`) and lets it go
//! (`/api/view/close`). The view decides what the page holds: the rows shown and a page of 50 on each side, and sends
//! only those the page lacks, so a scroll inside what it holds asks nothing of the database. Each window is served on
//! the request's thread, and its batch is the request's answer.
//!
//! A view's rows are those its route lists, in the order the list had as the view opened (`Lists::open_held`), each
//! conversation's included: mail that arrives while a view is open moves none of its rows, and a window is read by
//! those places (`Lists::held_rows`), each row as it stands now. A window holding a row the list no longer has (filed
//! off, or its whole conversation, or a conversation arriving mail joined to another, which goes on under the other's
//! thread) is not found, and the page opens its list again, as it does when the event stream says the list changed. An App holds the last `HELD` views opened, and a view past them is gone: asked for, it is
//! not found, and the page opens its list again.
//!
//! A view's id is counted from a place each run draws at random, so an id a page kept from before the server started
//! again names no view of this run (and is not found) rather than another list's.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use mm_app::{ListView, Refusal, RowSource, ViewBatch, ViewObserver};
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_mailbox::lists::{Held, HeldOrder, Tab};
use mm_mailbox::ports::{Opened, Order};
use serde_json::{Map, Value, json};

use crate::app::App;

/// Views an App holds at once: a page's lists, over a few tabs. Opening one more lets the oldest go.
pub const HELD: usize = 16;

/// The most rows a window may show: a tall screen's, many times over.
pub const MOST_SHOWN: u32 = 500;

/// The views open on one App, oldest first.
#[derive(Debug)]
pub struct Views {
    open: Mutex<Open>,
}

#[derive(Debug)]
struct Open {
    next: u32,
    held: VecDeque<(u32, Arc<Kept>)>,
}

/// A view and what it last said. `turn` keeps two requests on one view from taking each other's batch.
#[derive(Debug)]
struct Kept {
    view: Arc<ListView<Value>>,
    heard: Arc<Heard>,
    turn: Mutex<()>,
}

/// What a view said while one window was served: its batch, or why it had none.
#[derive(Debug, Default)]
struct Heard {
    batch: Mutex<Option<ViewBatch<Value>>>,
    refused: Mutex<Option<Refusal>>,
    /// The use case's own failure behind a refusal, which the request answers as its route would.
    failure: Mutex<Option<Failure>>,
}

impl ViewObserver<Value> for Heard {
    fn on_batch(&self, batch: ViewBatch<Value>) {
        *lock(&self.batch) = Some(batch);
    }

    fn on_refusal(&self, refusal: Refusal) {
        *lock(&self.refused) = Some(refusal);
    }
}

/// A held list's rows, read through the App's lists in the order it took as it opened.
struct Rows {
    app: Weak<App>,
    list: Held,
    order: Order,
    heard: Arc<Heard>,
}

impl RowSource<Value> for Rows {
    fn rows(&self, start: u32, end: u32) -> Result<Vec<Value>, Refusal> {
        let app = self.app.upgrade().ok_or_else(|| Refusal::storage("the app has closed"))?;
        let (start, end) = (usize::try_from(start).unwrap_or(usize::MAX), usize::try_from(end).unwrap_or(usize::MAX));
        app.reading.lists.held_rows(&self.list, &self.order, start, end).map_err(|failure| {
            *lock(&self.heard.failure) = Some(failure);
            Refusal::storage("the list could not be read")
        })
    }
}

impl Views {
    /// No views yet, their ids counted from a place drawn from the operating system's random source.
    pub fn new() -> Result<Views, getrandom::Error> {
        let mut drawn = [0u8; 4];
        getrandom::fill(&mut drawn)?;
        Ok(Views { open: Mutex::new(Open { next: u32::from_le_bytes(drawn), held: VecDeque::new() }) })
    }

    /// Open `list` as a view, held to the rows `tab` shows if it names one, and serve its first window if one is given.
    /// The answer names the view, how many rows the list has and how its sync went as it opened, as its route's first
    /// page says, and with a tab how many rows each tab holds.
    pub fn open(
        &self,
        app: &Arc<App>,
        list: Held,
        grouped: bool,
        tab: Option<Tab>,
        shown: Option<(u32, u32)>,
    ) -> Result<Value, Failure> {
        let opening = app.reading.lists.open_held(&list, grouped, tab.as_ref())?;
        let lists = &app.reading.lists;
        let (kept, total, counts, batch) = first_served(
            opening.order,
            |HeldOrder { order, counts }| {
                let total = u32::try_from(order.len()).unwrap_or(u32::MAX);
                let heard = Arc::new(Heard::default());
                let rows = Rows { app: Arc::downgrade(app), list: list.clone(), order, heard: heard.clone() };
                let view = ListView::serving(total, Box::new(rows), heard.clone());
                let kept = Arc::new(Kept { view, heard, turn: Mutex::new(()) });
                let batch = shown.map(|(first, count)| serve(&kept, first, count)).transpose()?;
                Ok((kept, total, counts, batch))
            },
            || lists.held_order(&list, grouped, tab.as_ref()),
        )?;
        let id = {
            let mut open = lock(&self.open);
            open.next = open.next.wrapping_add(1).max(1);
            let id = open.next;
            open.held.push_back((id, kept.clone()));
            while open.held.len() > HELD {
                open.held.pop_front();
            }
            id
        };
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("view".into(), json!(id));
        answer.insert("total".into(), json!(total));
        match opening.scan {
            Opened::Done => {}
            Opened::Syncing => _ = answer.insert("syncing".into(), json!(true)),
            Opened::SyncFailed => _ = answer.insert("sync_failed".into(), json!(true)),
            Opened::CatchingUp => _ = answer.insert("catching_up".into(), json!(true)),
        }
        if let Some(counts) = counts {
            answer.insert(
                "counts".into(),
                json!({"everything": counts.everything, "needs_you": counts.needs_you, "unread": counts.unread}),
            );
        }
        if let Some(batch) = batch {
            answer.insert("batch".into(), batch);
        }
        Ok(Value::Object(answer))
    }

    /// The page shows `count` rows from `first`: the rows it lacks of what it is to hold, or null when it lacks
    /// none.
    pub fn visible(&self, id: u32, first: u32, count: u32) -> Result<Value, Failure> {
        let kept = self.find(id)?;
        Ok(json!({"ok": true, "batch": serve(&kept, first, count)?}))
    }

    /// The page no longer shows the view.
    pub fn close(&self, id: u32) -> Result<Value, Failure> {
        let mut open = lock(&self.open);
        let at = open.held.iter().position(|(held, _)| *held == id).ok_or_else(gone)?;
        open.held.remove(at);
        Ok(json!({"ok": true}))
    }

    fn find(&self, id: u32) -> Result<Arc<Kept>, Failure> {
        let open = lock(&self.open);
        open.held.iter().find(|(held, _)| *held == id).map(|(_, kept)| kept.clone()).ok_or_else(gone)
    }
}

fn gone() -> Failure {
    Problem::not_found("This list is no longer open.").into()
}

/// How many times opening a view takes its list's order again, where a row of it went (filed off, or expunged by the
/// sync the open started) between taking the order and reading the first window.
const RETAKES: usize = 2;

/// A view opened over `order` and its first window served (`open`). Where that window finds the list changed since
/// the order was taken, the list is not found, and the order is taken again (`retake`), `RETAKES` times at most: the
/// view is held only once its first window is served.
fn first_served<O, T>(
    mut order: O,
    mut open: impl FnMut(O) -> Result<T, Failure>,
    mut retake: impl FnMut() -> Result<O, Failure>,
) -> Result<T, Failure> {
    for _ in 0..RETAKES {
        match open(order) {
            Err(Failure::Problem(problem)) if problem.kind == Kind::NotFound => order = retake()?,
            served => return served,
        }
    }
    open(order)
}

/// One window served, on this thread: the batch the view sent, or null when the page already holds every row.
fn serve(kept: &Kept, first: u32, count: u32) -> Result<Value, Failure> {
    let _turn = lock(&kept.turn);
    *lock(&kept.heard.batch) = None;
    *lock(&kept.heard.refused) = None;
    *lock(&kept.heard.failure) = None;
    kept.view.set_visible(first, count);
    if let Some(failure) = lock(&kept.heard.failure).take() {
        return Err(failure);
    }
    if lock(&kept.heard.refused).take().is_some() {
        return Err(Fault::new("ViewRefused").into());
    }
    match lock(&kept.heard.batch).take() {
        Some(batch) => serde_json::to_value(batch).map_err(|_| Fault::new("ViewUnwritten").into()),
        None => Ok(Value::Null),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A request that panicked while holding the lock left nothing half-made: each holds it for one assignment.
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use mm_kernel::errors::{Failure, Fault, Kind, Problem};

    use super::{RETAKES, first_served};

    fn changed() -> Failure {
        Problem::not_found("This list has changed since it opened.").into()
    }

    #[test]
    fn a_first_window_that_finds_the_list_changed_is_served_from_the_order_taken_again() {
        let taken = Cell::new(0);
        let served = first_served(
            0,
            |order| if order < 1 { Err(changed()) } else { Ok(order) },
            || {
                taken.set(taken.get() + 1);
                Ok(taken.get())
            },
        );
        assert_eq!(served.ok(), Some(1));
        assert_eq!(taken.get(), 1, "taken again once");
    }

    #[test]
    fn a_list_that_keeps_changing_is_not_found_once_the_retakes_are_spent() {
        let tries = Cell::new(0);
        let served = first_served(
            (),
            |()| -> Result<(), Failure> {
                tries.set(tries.get() + 1);
                Err(changed())
            },
            || Ok(()),
        );
        assert!(matches!(served, Err(Failure::Problem(p)) if p.kind == Kind::NotFound));
        assert_eq!(tries.get(), RETAKES + 1);
    }

    #[test]
    fn any_other_failure_is_answered_at_once() {
        let tries = Cell::new(0);
        let served = first_served(
            (),
            |()| -> Result<(), Failure> {
                tries.set(tries.get() + 1);
                Err(Fault::new("Broken").into())
            },
            || panic!("not taken again"),
        );
        assert_eq!(served, Err(Failure::Fault(Fault::new("Broken"))));
        assert_eq!(tries.get(), 1);
    }
}
