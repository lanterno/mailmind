//! The page's lists held as the core's views (#90): `mm_app::ListView` over the app's lists, a window at a time.
//!
//! The page opens a list (`/api/view/open`), says which of its rows it shows (`/api/view/visible`) and lets it go
//! (`/api/view/close`). The view decides what the page holds: the rows shown and a page of 50 on each side, and sends
//! only those the page lacks, so a scroll inside what it holds asks nothing of the database. Each window is served on
//! the request's thread, and its batch is the request's answer.
//!
//! A list is one of three kinds (`Of`). A real folder or every account's Inbox, and a search, take their order as the
//! view opens (`Lists::open_held`, `Search::order`) and read each window by those places, each row as it stands now
//! (`Lists::held_rows`, `Search::placed`): mail that arrives while a view is open moves none of its rows until the view
//! hears of it. The views that aren't folders (Snoozed, Muted, Waiting, Reply later) and the brief's lists are a
//! person's few marked conversations, read whole as their routes read them (`Lists::marked`, `Digest::list`): their
//! rows are held as the list stood when the view opened, or last heard a change. Every row is the contract's
//! (`mm_app::MessageRow`, as a session's lists and the shells' send them, not a route's JSON), whichever list it is
//! in: a search's result is one (`MessageRow::found`), and a row of Snoozed, Waiting or Reply later says in place of
//! when it came what that list says of it (`Lists::marked`).
//!
//! When the event stream says the list may have changed, the page asks its view to hear it (`/api/view/changed`): the
//! view takes its list again and sends only what moved (`ListView::changed`), the rows the page holds that the list
//! still holds as they were, from their old places to their new ones, and the rows it lacks now. That goes in the
//! answer, not on the stream, whose events carry ids and counts only. A window holding a row a list read by place no
//! longer has (filed off, or its whole conversation, or a conversation arriving mail joined to another, which goes on
//! under the other's thread), asked before the view heard the change, is not found, and the page opens its list again.
//! An App holds the last `HELD` views opened, and a view past them is gone: asked for, it is not found, and the page
//! opens its list again.
//!
//! A view's id is counted from a place each run draws at random, so an id a page kept from before the server started
//! again names no view of this run (and is not found) rather than another list's.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use mm_app::{ListView, MessageRow, Refusal, RowSource, ViewBatch, ViewObserver};
use mm_assistant::refusals::AiFailure;
use mm_discovery::search::{self, Asked, Listed};
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_mailbox::digest::{Brief, Copy};
use mm_mailbox::lists::{self, Held, HeldOrder, HeldRow, Marked, Only, Tab, TabCounts};
use mm_mailbox::ports::{Opened, Order};
use serde_json::{Map, Value, json};

use crate::app::App;

/// Views an App holds at once: a page's lists, over a few tabs. Opening one more lets the oldest go.
pub const HELD: usize = 16;

/// The most rows a window may show: a tall screen's, many times over.
pub const MOST_SHOWN: u32 = 500;

/// What a view is of, which it takes again as it hears a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Of {
    /// One account's real folder, or every account's Inbox, as one row a conversation when `grouped`, held to the rows
    /// one of the Inbox's tabs shows where `only` names one.
    Held { list: Held, grouped: bool, only: Option<Only> },
    /// A view that isn't a folder, over the account named or every account.
    Marked { list: Marked, account: Option<String> },
    /// What a search finds.
    Search(Asked),
    /// What needs you or is safe to file, or the brief's topic by its label.
    Brief(BriefList),
}

/// One of the brief's lists, as the page names it: a topic by the label the brief gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BriefList {
    NeedsYou,
    SafeToFile,
    Topic(String),
}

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

/// A view, what it last said, and the list it is of, which it takes again as it hears a change. `turn` keeps two
/// requests on one view from taking each other's batch.
#[derive(Debug)]
struct Kept {
    view: Arc<ListView<MessageRow>>,
    heard: Arc<Heard>,
    turn: Mutex<()>,
    of: Of,
    /// A search's results as the view last took them, by their row numbers: where the copy open in the reader stood.
    found: Mutex<Vec<i64>>,
}

/// What a view said while one window was served: its batch, or why it had none.
#[derive(Debug, Default)]
struct Heard {
    batch: Mutex<Option<ViewBatch<MessageRow>>>,
    refused: Mutex<Option<Refusal>>,
    /// The use case's own failure behind a refusal, which the request answers as its route would.
    failure: Mutex<Option<Failure>>,
}

impl ViewObserver<MessageRow> for Heard {
    fn on_batch(&self, batch: ViewBatch<MessageRow>) {
        *lock(&self.batch) = Some(batch);
    }

    fn on_refusal(&self, refusal: Refusal) {
        *lock(&self.refused) = Some(refusal);
    }
}

/// A list as it was taken, which its windows are read from until it is taken again: a held list's order, a search's
/// results by their row numbers (`open` the copy open in the reader, where it is held though no longer found), or a list
/// read whole, its rows as they stood. Every row is the contract's (`MessageRow`), as every shell's list shows one.
#[derive(Debug)]
enum Taken {
    Held { list: Held, order: Order },
    Found { asked: Asked, pks: Vec<i64>, open: Option<i64> },
    Whole(Vec<MessageRow>),
}

impl Taken {
    fn len(&self) -> u32 {
        let n = match self {
            Taken::Held { order, .. } => order.len(),
            Taken::Found { pks, .. } => pks.len(),
            Taken::Whole(rows) => rows.len(),
        };
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// A search's results, by their row numbers; none of any other list.
    fn found(&self) -> Vec<i64> {
        match self {
            Taken::Found { pks, .. } => pks.clone(),
            _ => Vec::new(),
        }
    }

    /// A search's results with `keep`, the copy open in the reader, held where it stood among the results `was`, though
    /// the search no longer finds it: read, a message opened from `is:unread` stays until the reader moves on, as it does
    /// in the Inbox's tabs. Any other list as it is.
    fn holding(self, app: &App, was: &[i64], keep: Option<&lists::Kept>) -> Result<Taken, Failure> {
        match (self, keep) {
            (Taken::Found { asked, pks, .. }, Some(keep)) => {
                let copies = app.discovery.search.copies_open(keep.key, &keep.folder, keep.uid)?;
                let (pks, open) = search::holding(pks, was, &copies);
                Ok(Taken::Found { asked, pks, open })
            }
            (taken, _) => Ok(taken),
        }
    }
}

/// A list taken, how its sync went as it was, and with a tab how many rows each tab holds.
struct Taking {
    taken: Taken,
    counts: Option<TabCounts>,
    scan: Opened,
}

/// A list's rows, read through the App in the order it was taken in.
struct Rows {
    app: Weak<App>,
    taken: Taken,
    heard: Arc<Heard>,
}

impl RowSource<MessageRow> for Rows {
    fn rows(&self, start: u32, end: u32) -> Result<Vec<MessageRow>, Refusal> {
        let app = self.app.upgrade().ok_or_else(|| Refusal::storage("the app has closed"))?;
        let (start, end) = (usize::try_from(start).unwrap_or(usize::MAX), usize::try_from(end).unwrap_or(usize::MAX));
        let unread = |failure| {
            *lock(&self.heard.failure) = Some(failure);
            Refusal::storage("the list could not be read")
        };
        match &self.taken {
            Taken::Held { list, order } => {
                let held = app.reading.lists.held_rows(list, order, start, end).map_err(unread)?;
                listed(held, order.grouped())
            }
            Taken::Found { asked, pks, open } => {
                let found = app.discovery.search.placed(asked, cut(pks, start, end), *open).map_err(unread)?;
                found.into_iter().map(|Listed { found, when }| MessageRow::found(&found, when)).collect()
            }
            Taken::Whole(rows) => Ok(cut(rows, start, end).to_vec()),
        }
    }
}

/// The contract's rows of `held`, a list's rows as the Mailbox reads them, each standing for a whole conversation where
/// the list is `grouped`.
fn listed(held: Vec<HeldRow>, grouped: bool) -> Result<Vec<MessageRow>, Refusal> {
    held.into_iter().map(|HeldRow { row, when }| MessageRow::listed(&row, grouped, when)).collect()
}

/// A list read whole, its rows the contract's: refused as a fault where one can't be (a copy with no key).
fn whole(held: Vec<HeldRow>, grouped: bool) -> Result<Taking, Failure> {
    let rows = listed(held, grouped).map_err(|_| Failure::from(Fault::new("RowUnlisted")))?;
    Ok(Taking { taken: Taken::Whole(rows), counts: None, scan: Opened::Done })
}

/// The places from `start` up to `end`, held to the list's ends.
fn cut<T>(all: &[T], start: usize, end: usize) -> &[T] {
    let end = end.min(all.len());
    &all[start.min(end)..end]
}

/// `of` taken as it stands now, held to `tab` where it is one of the Inbox's: as the view opens (`opening`), a
/// folder's sync started as its route's first page starts it, and else with none started.
fn take(app: &App, of: &Of, tab: Option<&Tab>, opening: bool) -> Result<Taking, Failure> {
    Ok(match of {
        Of::Held { list, grouped, .. } => {
            let lists = &app.reading.lists;
            let (HeldOrder { order, counts }, scan) = if opening {
                let opening = lists.open_held(list, *grouped, tab)?;
                (opening.order, opening.scan)
            } else {
                (lists.held_order(list, *grouped, tab)?, Opened::Done)
            };
            Taking { taken: Taken::Held { list: list.clone(), order }, counts, scan }
        }
        Of::Marked { list, account } => whole(app.reading.lists.marked(account.as_deref(), *list)?, list.grouped())?,
        Of::Search(asked) if asked.q.is_empty() => whole(Vec::new(), false)?,
        Of::Search(asked) => {
            let pks = app.discovery.search.order(asked)?;
            Taking { taken: Taken::Found { asked: asked.clone(), pks, open: None }, counts: None, scan: Opened::Done }
        }
        Of::Brief(list) => whole(app.reading.digest.list(&briefed(app, list)?)?, false)?,
    })
}

/// The brief's list `list` names, a topic by the copies the brief kept for it: none where the brief has no topic of
/// that label (or none is kept), which reads nothing of the AI.
fn briefed(app: &App, list: &BriefList) -> Result<Brief, Failure> {
    let label = match list {
        BriefList::NeedsYou => return Ok(Brief::NeedsYou),
        BriefList::SafeToFile => return Ok(Brief::SafeToFile),
        BriefList::Topic(label) => label,
    };
    let kept = app.assistant.asking.briefing(false, false).map_err(|failure| match failure {
        AiFailure::Failure(failure) => failure,
        AiFailure::NotSent(_) => Fault::new("BriefNotRead").into(),
    })?;
    let groups = kept.get("groups").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let group = groups.iter().find(|g| g.get("label").and_then(Value::as_str) == Some(label.as_str()));
    let messages = group.and_then(|g| g.get("messages")).and_then(Value::as_array).map(Vec::as_slice);
    let copies = messages
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            Some(Copy {
                key: m.get("key")?.as_i64()?,
                folder: m.get("folder")?.as_str()?.to_owned(),
                uid: m.get("uid")?.as_i64()?,
            })
        })
        .collect();
    Ok(Brief::Topic(copies))
}

impl Views {
    /// No views yet, their ids counted from a place drawn from the operating system's random source.
    pub fn new() -> Result<Views, getrandom::Error> {
        let mut drawn = [0u8; 4];
        getrandom::fill(&mut drawn)?;
        Ok(Views { open: Mutex::new(Open { next: u32::from_le_bytes(drawn), held: VecDeque::new() }) })
    }

    /// Open `of` as a view, held to the rows `keep` with its tab shows where it is one of the Inbox's, and serve its
    /// first window if one is given. The answer names the view, how many rows the list has and how its sync went as it
    /// opened, as its route's first page says, and with a tab how many rows each tab holds.
    pub fn open(
        &self,
        app: &Arc<App>,
        of: Of,
        keep: Option<lists::Kept>,
        shown: Option<(u32, u32)>,
    ) -> Result<Value, Failure> {
        let tab = tab_of(&of, keep);
        let opening = take(app, &of, tab.as_ref(), true)?;
        let scan = opening.scan;
        let (kept, total, counts, batch) = first_served(
            opening,
            |Taking { taken, counts, .. }| {
                let (total, found) = (taken.len(), taken.found());
                let heard = Arc::new(Heard::default());
                let rows = Rows { app: Arc::downgrade(app), taken, heard: heard.clone() };
                let view = ListView::serving(total, Box::new(rows), heard.clone());
                let kept =
                    Arc::new(Kept { view, heard, turn: Mutex::new(()), of: of.clone(), found: Mutex::new(found) });
                let batch = shown.map(|(first, count)| serve(&kept, first, count)).transpose()?;
                Ok((kept, total, counts, batch))
            },
            || take(app, &of, tab.as_ref(), false),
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
        match scan {
            Opened::Done => {}
            Opened::Syncing => _ = answer.insert("syncing".into(), json!(true)),
            Opened::SyncFailed => _ = answer.insert("sync_failed".into(), json!(true)),
            Opened::CatchingUp => _ = answer.insert("catching_up".into(), json!(true)),
        }
        if let Some(counts) = counts {
            answer.insert("counts".into(), counted(counts));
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

    /// The list the view is of may have changed: it takes the list again and answers what moved of the rows the page
    /// holds (null when nothing did), and with a tab how many rows each tab holds now. A tab, and a search, holds `keep`,
    /// the copy open in the reader now, where it stands (the reader may have moved on since the view opened). Not found
    /// where the view is gone, or where the list keeps changing between taking its order and reading it.
    pub fn changed(&self, app: &Arc<App>, id: u32, keep: Option<lists::Kept>) -> Result<Value, Failure> {
        let kept = self.find(id)?;
        let tab = tab_of(&kept.of, keep.clone());
        let was = lock(&kept.found).clone();
        let retake = || {
            let taking = take(app, &kept.of, tab.as_ref(), false)?;
            Ok(Taking { taken: taking.taken.holding(app, &was, keep.as_ref())?, ..taking })
        };
        let (batch, counts) =
            first_served(retake()?, |Taking { taken, counts, .. }| Ok((hear(&kept, app, taken)?, counts)), retake)?;
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("batch".into(), batch);
        if let Some(counts) = counts {
            answer.insert("counts".into(), counted(counts));
        }
        Ok(Value::Object(answer))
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

/// The Inbox's tab a held list is held to, with the copy open in the reader: none for any other list.
fn tab_of(of: &Of, keep: Option<lists::Kept>) -> Option<Tab> {
    match of {
        Of::Held { only: Some(only), .. } => Some(Tab { only: *only, keep }),
        _ => None,
    }
}

fn gone() -> Failure {
    Problem::not_found("This list is no longer open.").into()
}

/// How many rows each of a held list's tabs holds, as the page reads them.
fn counted(counts: TabCounts) -> Value {
    json!({"everything": counts.everything, "needs_you": counts.needs_you, "unread": counts.unread})
}

/// How many times opening a view takes its list again, where a row of it went (filed off, or expunged by the sync the
/// open started) between taking it and reading the first window.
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
    said(kept, |view| view.set_visible(first, count))
}

/// The list `kept` is of read again as `taken` now: what moved of what the page holds, or null when nothing did.
/// Where its rows can't be read the view stays as it was.
fn hear(kept: &Kept, app: &Arc<App>, taken: Taken) -> Result<Value, Failure> {
    let (total, found) = (taken.len(), taken.found());
    let rows = Rows { app: Arc::downgrade(app), taken, heard: kept.heard.clone() };
    let said = said(kept, |view| view.changed(total, Box::new(rows)))?;
    *lock(&kept.found) = found;
    Ok(said)
}

/// What the view said as `ask` was put to it, on this thread: its batch, or null when it sent none.
fn said(kept: &Kept, ask: impl FnOnce(&ListView<MessageRow>)) -> Result<Value, Failure> {
    let _turn = lock(&kept.turn);
    *lock(&kept.heard.batch) = None;
    *lock(&kept.heard.refused) = None;
    *lock(&kept.heard.failure) = None;
    ask(&kept.view);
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
