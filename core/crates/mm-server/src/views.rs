//! The lists every client shows, held as the core's views (#90): `mm_app::ListView` over the app's lists, a window at a
//! time.
//!
//! A shell opens a list (`Views::open`), says which of its rows it shows (`show`), has it hear that mail changed
//! (`hear`) and lets it go (`close`). The view decides what the shell holds: the rows shown and a page of 50 on each
//! side, and sends only those the shell lacks, so a scroll inside what it holds asks nothing of the database.
//!
//! A list is taken in one of three ways (`Taken`). A real folder or every account's Inbox, and a search, take their
//! order as the view opens (`Lists::open_held`, `Search::order`) and read each window by those places, each row as it
//! stands now (`Lists::held_rows`, `Search::placed`): mail that arrives while a view is open moves none of its rows
//! until the view hears of it. The lists that aren't folders (Snoozed, Muted, Waiting, Reply later) and the brief's are
//! a person's few marked conversations, read whole (`Lists::marked`, `Digest::list`): their rows are held as the list
//! stood when the view opened, or last heard a change. Every row is the contract's `MessageRow`, whichever list it is
//! in, and a row of Snoozed, Waiting or Reply later says in place of when it came what that list says of it
//! (`Lists::marked`).
//!
//! When the event stream says the list may have changed, a shell has its view hear it: the view takes its list again
//! and sends only what moved (`ListView::changed`), the rows the shell holds that the list still holds as they were,
//! from their old places to their new ones, and the rows it lacks now. That goes in the answer, not on the stream,
//! whose events carry ids and counts only. A window holding a row a list read by place no longer has (filed off, or its
//! whole conversation, or a conversation arriving mail joined to another, which goes on under the other's thread),
//! asked before the view heard the change, is not found, and the shell opens its list again.
//!
//! An App holds the `HELD` views last asked anything, and one past them is gone: asked for, it is not found, and the
//! shell opens its list again. A view's id is counted from a place each run draws at random, so an id a shell kept from
//! before the program started again names no view of this run, rather than another list's.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use mm_app::{
    CloseView, FindRow, FolderSync, HearChange, ListView, MailLane, MailList, MailTab, MessageRow, OpenList,
    OpenedList, RowSource, RowsShown, ShowRows, TabCounts, ViewAnswer,
};
use mm_assistant::refusals::AiFailure;
use mm_discovery::search::{self, Asked, Lane, Listed};
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::{MessageCopy, RowName};
use mm_mailbox::digest::Brief;
use mm_mailbox::lists::{self, Held, HeldOrder, HeldRow, Marked, Only, Tab};
use mm_mailbox::ports::{Opened, Order};
use serde_json::Value;

use crate::app::App;

/// Views an App holds at once: its shells' lists, over a few windows. Opening one more lets go of the one asked for
/// longest ago.
pub const HELD: usize = 16;

/// The views open on one App, the one asked for longest ago first.
#[derive(Debug)]
pub struct Views {
    open: Mutex<Open>,
}

#[derive(Debug)]
struct Open {
    next: u32,
    held: VecDeque<(u32, Arc<Kept>)>,
}

/// A view, and the list it is of, which it takes again as it hears a change. Its lock lets one request in at a time, so
/// what a shell is sent follows on from what it was sent before.
#[derive(Debug)]
struct Kept {
    list: MailList,
    view: Mutex<ListView<Rows>>,
}

/// A list as it was taken, which its windows are read from until it is taken again: a held list's order, a search's
/// results by their row numbers (`open` the copy open in the reader, where it is held though no longer found), or a list
/// read whole, its rows as they stood.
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
    fn found(&self) -> &[i64] {
        match self {
            Taken::Found { pks, .. } => pks,
            _ => &[],
        }
    }
}

/// A list taken, how its sync went as it was, and with a tab how many rows each tab holds.
struct Taking {
    taken: Taken,
    counts: Option<TabCounts>,
    sync: FolderSync,
}

/// A list's rows, read through the App in the order it was taken in.
struct Rows {
    app: Weak<App>,
    taken: Taken,
}

impl std::fmt::Debug for Rows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Rows").field(&self.taken.len()).finish()
    }
}

impl RowSource for Rows {
    type Row = MessageRow;
    type Refused = Failure;

    fn rows(&self, start: u32, end: u32) -> Result<Vec<MessageRow>, Failure> {
        let app = self.app.upgrade().ok_or(Fault::new("AppClosed"))?;
        let (start, end) = (usize::try_from(start).unwrap_or(usize::MAX), usize::try_from(end).unwrap_or(usize::MAX));
        match &self.taken {
            Taken::Held { list, order } => {
                listed(app.reading.lists.held_rows(list, order, start, end)?, order.grouped())
            }
            Taken::Found { asked, pks, open } => {
                let found = app.discovery.search.placed(asked, cut(pks, start, end), *open)?;
                found.into_iter().map(|Listed { found, when }| row(MessageRow::found(&found, when))).collect()
            }
            Taken::Whole(rows) => Ok(cut(rows, start, end).to_vec()),
        }
    }
}

/// The contract's row, or a fault where one can't be made: of a copy with no key.
fn row(made: Result<MessageRow, mm_app::Refusal>) -> Result<MessageRow, Failure> {
    made.map_err(|_| Fault::new("RowUnlisted").into())
}

/// The contract's rows of `held`, a list's rows as the Mailbox reads them, each standing for a conversation where the
/// list is `grouped`.
fn listed(held: Vec<HeldRow>, grouped: bool) -> Result<Vec<MessageRow>, Failure> {
    held.into_iter().map(|HeldRow { row: read, when }| row(MessageRow::listed(&read, grouped, when))).collect()
}

/// The places from `start` up to `end`, held to the list's ends.
fn cut<T>(all: &[T], start: usize, end: usize) -> &[T] {
    let end = end.min(all.len());
    &all[start.min(end)..end]
}

/// `list` taken as it stands now, for the reader who has `keep` open: as the view opens (`was` none), a folder's sync
/// started; and as it hears a change, with none started, a search holding `keep` where it stood among the results
/// `was`.
fn take(app: &App, list: &MailList, keep: Option<&RowName>, was: Option<&[i64]>) -> Result<Taking, Failure> {
    let marked = |account: &Option<String>, list: Marked| -> Result<Taking, Failure> {
        whole(app.reading.lists.marked(account.as_deref(), list)?, list.grouped())
    };
    match list {
        MailList::Folder { account, folder, grouped, only } => {
            let list = Held::Folder { account: account.clone(), folder: folder.clone() };
            held(app, list, *grouped, *only, keep, was.is_none())
        }
        MailList::Inboxes { grouped, only } => held(app, Held::Inboxes, *grouped, *only, keep, was.is_none()),
        MailList::Snoozed { account } => marked(account, Marked::Snoozed),
        MailList::Muted { account } => marked(account, Marked::Muted),
        MailList::Waiting { account } => marked(account, Marked::Waiting),
        MailList::ReplyLater { account } => marked(account, Marked::ReplyLater),
        MailList::Search { q, account, thread, lane } => {
            let q = mm_kernel::text::strip(q).to_owned();
            let thread = thread.clone().filter(|thread| !thread.is_empty());
            found(app, Asked { q, account: account.clone(), thread, lane: lane.map(lane_of) }, keep, was)
        }
        MailList::NeedsYou {} => whole(app.reading.digest.list(&Brief::NeedsYou)?, false),
        MailList::SafeToFile {} => whole(app.reading.digest.list(&Brief::SafeToFile)?, false),
        MailList::Topic { label } => whole(app.reading.digest.list(&topic(app, label)?)?, false),
    }
}

fn lane_of(lane: MailLane) -> Lane {
    match lane {
        MailLane::Feed => Lane::Feed,
        MailLane::Papertrail => Lane::Papertrail,
    }
}

/// A list read whole.
fn whole(held: Vec<HeldRow>, grouped: bool) -> Result<Taking, Failure> {
    Ok(Taking { taken: Taken::Whole(listed(held, grouped)?), counts: None, sync: FolderSync::Done })
}

/// A folder or the Inboxes, by the order of its rows: those `only` shows where it is an Inbox's tab, which holds
/// `keep`.
fn held(
    app: &App,
    list: Held,
    grouped: bool,
    only: Option<MailTab>,
    keep: Option<&RowName>,
    opening: bool,
) -> Result<Taking, Failure> {
    let tab = only.map(|only| {
        let only = match only {
            MailTab::Everything => Only::Everything,
            MailTab::NeedsYou => Only::NeedsYou,
            MailTab::Unread => Only::Unread,
        };
        Tab { only, keep: keep.cloned() }
    });
    let (HeldOrder { order, counts }, scan) = if opening {
        let opening = app.reading.lists.open_held(&list, grouped, tab.as_ref())?;
        (opening.order, opening.scan)
    } else {
        (app.reading.lists.held_order(&list, grouped, tab.as_ref())?, Opened::Done)
    };
    let sync = match scan {
        Opened::Done => FolderSync::Done,
        Opened::Syncing => FolderSync::Syncing,
        Opened::SyncFailed => FolderSync::Failed,
        Opened::CatchingUp => FolderSync::CatchingUp,
    };
    Ok(Taking { taken: Taken::Held { list, order }, counts: counts.map(counted), sync })
}

/// A search's results, by their row numbers; none of an empty one. As it hears a change, the copy the reader has open
/// is held where it stood among them, though the search no longer finds it: read, a message opened from `is:unread`
/// stays until the reader moves on, as it does in the Inbox's tabs.
fn found(app: &App, asked: Asked, keep: Option<&RowName>, was: Option<&[i64]>) -> Result<Taking, Failure> {
    if asked.q.is_empty() {
        return whole(Vec::new(), false);
    }
    let search = &app.discovery.search;
    let mut results = (search.order(&asked)?, None);
    if let (Some(keep), Some(was)) = (keep, was) {
        results = search::holding(results.0, was, &search.copies_open(&keep.copy)?);
    }
    let (pks, open) = results;
    Ok(Taking { taken: Taken::Found { asked, pks, open }, counts: None, sync: FolderSync::Done })
}

/// The brief's topic of this label, by the copies the brief kept for it: none where it has none (or none is kept),
/// which reads nothing of the AI.
fn topic(app: &App, label: &str) -> Result<Brief, Failure> {
    let kept = app.assistant.asking.briefing(false, false).map_err(|failure| match failure {
        AiFailure::Failure(failure) => failure,
        AiFailure::NotSent(_) => Fault::new("BriefNotRead").into(),
    })?;
    let groups = kept.get("groups").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let group = groups.iter().find(|g| g.get("label").and_then(Value::as_str) == Some(label));
    let messages = group.and_then(|g| g.get("messages")).and_then(Value::as_array).map(Vec::as_slice);
    let copies = messages
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            Some(MessageCopy::new(m.get("key")?.as_i64()?, m.get("folder")?.as_str()?, m.get("uid")?.as_i64()?))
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

    /// Open a list as a view, and serve its first window. A folder's sync starts as it does.
    pub fn open(&self, app: &Arc<App>, OpenList { list, keep, shown }: OpenList) -> Result<OpenedList, Failure> {
        named(&list)?;
        let shown = few(shown)?;
        let opening = take(app, &list, keep.as_ref(), None)?;
        let sync = opening.sync;
        let ((view, batch), counts) = served(
            opening,
            |Taking { taken, counts, .. }| {
                let total = taken.len();
                Ok((ListView::open(total, Rows { app: Arc::downgrade(app), taken }, shown)?, counts))
            },
            || take(app, &list, keep.as_ref(), Some(&[])),
        )?;
        let mut open = lock(&self.open);
        open.next = open.next.wrapping_add(1).max(1);
        let (id, leaves_out) = (open.next, list.leaves_out());
        open.held.push_back((id, Arc::new(Kept { list, view: Mutex::new(view) })));
        while open.held.len() > HELD {
            open.held.pop_front();
        }
        Ok(OpenedList { view: id, batch, sync, counts, leaves_out })
    }

    /// A shell shows other rows of a view: those it lacks of what it is to hold, or none where it lacks none.
    pub fn show(&self, ShowRows { view, shown }: ShowRows) -> Result<ViewAnswer, Failure> {
        let shown = few(shown)?;
        let kept = self.find(view)?;
        let batch = lock(&kept.view).show(shown)?;
        Ok(ViewAnswer { batch, counts: None })
    }

    /// The list a view is of may have changed: it takes the list again and answers what moved of the rows its shell
    /// holds, or none where nothing did. Not found where the view is gone, or where the list keeps changing between
    /// taking its order and reading it.
    pub fn hear(&self, app: &Arc<App>, HearChange { view, keep }: HearChange) -> Result<ViewAnswer, Failure> {
        let kept = self.find(view)?;
        let mut view = lock(&kept.view);
        let was = view.source().taken.found().to_vec();
        let again = || take(app, &kept.list, keep.as_ref(), Some(&was));
        let (batch, counts) = served(
            again()?,
            |Taking { taken, counts, .. }| {
                Ok((view.changed(taken.len(), Rows { app: Arc::downgrade(app), taken })?, counts))
            },
            again,
        )?;
        Ok(ViewAnswer { batch, counts })
    }

    /// Its shell no longer shows the view.
    pub fn close(&self, CloseView { view }: CloseView) -> Result<(), Failure> {
        let mut open = lock(&self.open);
        let at = open.held.iter().position(|(held, _)| *held == view).ok_or_else(gone)?;
        open.held.remove(at);
        Ok(())
    }

    /// The view `id` names, which its shell still shows: it is the last to go now.
    fn find(&self, id: u32) -> Result<Arc<Kept>, Failure> {
        let mut open = lock(&self.open);
        let at = open.held.iter().position(|(held, _)| *held == id).ok_or_else(gone)?;
        let asked = open.held.remove(at).ok_or_else(gone)?;
        let kept = asked.1.clone();
        open.held.push_back(asked);
        Ok(kept)
    }
}

/// The row a folder lists of one message. Not found where it lists none, as for mail snoozed, muted or on its way out.
pub fn find_row(app: &App, FindRow { account, folder, uid, key }: FindRow) -> Result<MessageRow, Failure> {
    let HeldRow { row: read, when } = app.reading.lists.listed_row(&account, &folder, uid, key.map(|key| key.0))?;
    row(MessageRow::listed(&read, false, when))
}

/// A list that names an account names one: an empty name is no account's, and would list nothing and say nothing of
/// why.
fn named(list: &MailList) -> Result<(), Problem> {
    if list.account() == Some("") { Err(Problem::bad_request()) } else { Ok(()) }
}

fn few(shown: RowsShown) -> Result<RowsShown, Problem> {
    if shown.too_many() { Err(Problem::refused("Show fewer rows at once.")) } else { Ok(shown) }
}

fn gone() -> Failure {
    Problem::not_found("This list is no longer open.").into()
}

fn counted(counts: lists::TabCounts) -> TabCounts {
    let of = |rows: usize| u32::try_from(rows).unwrap_or(u32::MAX);
    TabCounts { everything: of(counts.everything), needs_you: of(counts.needs_you), unread: of(counts.unread) }
}

/// How many times a list is taken again, where a row of it went (filed off, or expunged by the sync its opening
/// started) between taking it and reading its rows.
const RETAKES: usize = 2;

/// What `serve` makes of a list as it was taken. Where it finds the list changed since, which it says as not found, the
/// list is taken again (`again`), `RETAKES` times at most.
fn served<O, T>(
    mut taken: O,
    mut serve: impl FnMut(O) -> Result<T, Failure>,
    mut again: impl FnMut() -> Result<O, Failure>,
) -> Result<T, Failure> {
    for _ in 0..RETAKES {
        match serve(taken) {
            Err(Failure::Problem(problem)) if problem.kind == Kind::NotFound => taken = again()?,
            served => return served,
        }
    }
    serve(taken)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A request that panicked while holding a lock left nothing half-made: the views' is held for one change to the
    // list of them, and a view changes only once the rows it reads are read.
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use mm_kernel::errors::{Failure, Fault, Kind, Problem};

    use super::{RETAKES, served};

    fn changed() -> Failure {
        Problem::not_found("This list has changed since it opened.").into()
    }

    #[test]
    fn a_first_window_that_finds_the_list_changed_is_served_from_the_order_taken_again() {
        let taken = Cell::new(0);
        let done = served(
            0,
            |order| if order < 1 { Err(changed()) } else { Ok(order) },
            || {
                taken.set(taken.get() + 1);
                Ok(taken.get())
            },
        );
        assert_eq!(done.ok(), Some(1));
        assert_eq!(taken.get(), 1, "taken again once");
    }

    #[test]
    fn a_list_that_keeps_changing_is_not_found_once_the_retakes_are_spent() {
        let tries = Cell::new(0);
        let done = served(
            (),
            |()| -> Result<(), Failure> {
                tries.set(tries.get() + 1);
                Err(changed())
            },
            || Ok(()),
        );
        assert!(matches!(done, Err(Failure::Problem(p)) if p.kind == Kind::NotFound));
        assert_eq!(tries.get(), RETAKES + 1);
    }

    #[test]
    fn any_other_failure_is_answered_at_once() {
        let tries = Cell::new(0);
        let done = served(
            (),
            |()| -> Result<(), Failure> {
                tries.set(tries.get() + 1);
                Err(Fault::new("Broken").into())
            },
            || panic!("not taken again"),
        );
        assert_eq!(done, Err(Failure::Fault(Fault::new("Broken"))));
        assert_eq!(tries.get(), 1);
    }
}
