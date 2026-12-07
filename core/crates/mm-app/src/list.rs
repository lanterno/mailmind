//! The message list as a view: the core holds the order, the shell holds only the rows near the screen.
//!
//! A shell says which rows are visible with `set_visible`. The core answers with a `ViewBatch` holding the rows
//! the shell does not have yet, and the range it should keep. Rows load a page at a time, with one page kept on
//! each side, so a scroll of a few rows sends nothing and a shell's memory does not grow with the mailbox.
//! Calls that arrive faster than the core can answer collapse into one: only the latest window is served.

use std::sync::{Arc, Mutex, Weak, mpsc};

use mm_kernel::{MessageKey, Refusal};
use mm_store::ListRow;
use serde::{Deserialize, Serialize};

use crate::{Inner, Job, Runner, lock};

/// Which messages a list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ListQuery {
    /// The accounts whose mail is merged into the list.
    pub accounts: Vec<String>,
    pub folder: String,
}

/// One row as a list shows it. What every platform would have to agree on is decided here: which name stands
/// for the sender, and how much of the text shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MessageRow {
    pub key: MessageKey,
    pub sender: String,
    pub subject: String,
    pub snippet: String,
    /// Seconds since 1970 UTC; 0 when the message has no date. The shell formats it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub date: i64,
    pub unread: bool,
    pub flagged: bool,
    pub attachment: bool,
}

/// Rows that start at one position in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export, concrete(R = MessageRow)))]
pub struct RowRange<R = MessageRow> {
    pub first: u32,
    pub rows: Vec<R>,
}

/// What a view sends a shell: the rows it lacks, and which to keep.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export, concrete(R = MessageRow)))]
pub struct ViewBatch<R = MessageRow> {
    /// Rows in the whole list.
    pub total: u32,
    /// The shell keeps rows from `held_first` for `held_count` rows, and drops any others it has.
    pub held_first: u32,
    pub held_count: u32,
    /// Rows the shell does not have yet, all inside the held range.
    pub ranges: Vec<RowRange<R>>,
}

/// What a shell gives a view to hear from it. Calls come on the core's thread: the shell moves to its own.
pub trait ViewObserver<R = MessageRow>: Send + Sync {
    fn on_batch(&self, batch: ViewBatch<R>);
    fn on_refusal(&self, refusal: Refusal);
}

/// Where a view's rows come from, by their place in the list. A session's own lists read them from the store in
/// the order it took as the list opened; a program that binds lists of its own (the server, whose rows are what
/// its routes list) gives a view a source of its own with `ListView::serving`.
pub trait RowSource<R>: Send + Sync {
    /// The rows from `start` up to `end`, which the view has held to the list's total.
    fn rows(&self, start: u32, end: u32) -> Result<Vec<R>, Refusal>;
}

/// An open list. Dropping the last handle to it cancels whatever it was about to do.
pub struct ListView<R = MessageRow> {
    total: u32,
    source: Box<dyn RowSource<R>>,
    observer: Arc<dyn ViewObserver<R>>,
    state: Mutex<State>,
    serving: Mutex<()>,
    page: u32,
    /// The session whose runner serves this view, or none to serve each window on the caller's thread.
    session: Option<Weak<Inner>>,
    me: Weak<ListView<R>>,
}

impl<R> std::fmt::Debug for ListView<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListView").field("total", &self.total).finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    wanted: Option<(u32, u32)>,
    queued: bool,
    held: (u32, u32),
    sent: bool,
}

/// Snippets are cut to this many characters: a list never shows more.
const SNIPPET_CHARS: usize = 140;

/// A session's list: the order it took from the store as the list opened, read a window at a time.
struct Stored {
    order: Vec<i64>,
    session: Weak<Inner>,
}

impl RowSource<MessageRow> for Stored {
    fn rows(&self, start: u32, end: u32) -> Result<Vec<MessageRow>, Refusal> {
        let inner = self.session.upgrade().ok_or_else(|| Refusal::storage("the session has closed"))?;
        let pks = self.order.get(start as usize..end as usize).ok_or_else(|| Refusal::not_found("these rows"))?;
        let found = lock(&inner.store).rows(pks)?;
        found
            .into_iter()
            .map(|row| row.map(shown).ok_or_else(|| Refusal::not_found("a message in this list")))
            .collect()
    }
}

impl ListView<MessageRow> {
    pub(crate) fn new(order: Vec<i64>, observer: Arc<dyn ViewObserver>, inner: &Arc<Inner>) -> Arc<ListView> {
        let total = u32::try_from(order.len()).unwrap_or(u32::MAX);
        let source = Box::new(Stored { order, session: Arc::downgrade(inner) });
        ListView::made(total, source, observer, inner.page, Some(Arc::downgrade(inner)))
    }
}

impl<R: Send + Sync + 'static> ListView<R> {
    /// A list of `total` rows read from `source`, a page at a time as a session's are, each window served on the
    /// caller's thread before `set_visible` returns: for a program that answers a request with the batch it makes,
    /// as the server does.
    pub fn serving(total: u32, source: Box<dyn RowSource<R>>, observer: Arc<dyn ViewObserver<R>>) -> Arc<ListView<R>> {
        ListView::made(total, source, observer, crate::PAGE, None)
    }

    fn made(
        total: u32,
        source: Box<dyn RowSource<R>>,
        observer: Arc<dyn ViewObserver<R>>,
        page: u32,
        session: Option<Weak<Inner>>,
    ) -> Arc<ListView<R>> {
        Arc::new_cyclic(|me| ListView {
            total,
            source,
            observer,
            state: Mutex::new(State::default()),
            serving: Mutex::new(()),
            page,
            session,
            me: me.clone(),
        })
    }

    /// Rows in the whole list.
    pub fn total(&self) -> u32 {
        self.total
    }

    /// The shell shows rows from `first`, `count` of them. The answer comes through the observer.
    pub fn set_visible(&self, first: u32, count: u32) {
        let inner = match &self.session {
            None => None,
            Some(session) => match session.upgrade() {
                Some(inner) => Some(inner),
                None => return,
            },
        };
        {
            let mut state = lock(&self.state);
            state.wanted = Some((first, count));
            if state.queued {
                return;
            }
            state.queued = true;
        }
        match inner.as_deref().map(|inner| &inner.runner) {
            None | Some(Runner::Inline) => self.serve(),
            Some(Runner::Thread(worker)) => {
                let me: Weak<dyn Served> = self.me.clone();
                if worker.send(Job::Serve(me)).is_err() {
                    lock(&self.state).queued = false;
                }
            }
        }
    }
}

/// A view a session's thread serves, whatever its rows are.
pub(crate) trait Served: Send + Sync {
    fn serve(&self);
}

impl<R: Send + Sync + 'static> Served for ListView<R> {
    fn serve(&self) {
        let _one_at_a_time = lock(&self.serving);
        let (first, count, held, sent) = {
            let mut state = lock(&self.state);
            state.queued = false;
            let Some((first, count)) = state.wanted.take() else {
                return;
            };
            (first, count, state.held, state.sent)
        };
        let total = self.total;
        let wanted = held_range(first, count, total, self.page);
        if sent && wanted == held {
            return;
        }
        let mut ranges = Vec::new();
        for (start, end) in missing(wanted, held) {
            match self.source.rows(start, end) {
                Ok(rows) => ranges.push(RowRange { first: start, rows }),
                Err(refusal) => return self.observer.on_refusal(refusal),
            }
        }
        {
            let mut state = lock(&self.state);
            state.held = wanted;
            state.sent = true;
        }
        self.observer.on_batch(ViewBatch { total, held_first: wanted.0, held_count: wanted.1 - wanted.0, ranges });
    }
}

/// The thread that serves views for a session. It ends when the session does.
pub(crate) fn spawn_worker() -> Result<mpsc::Sender<Job>, Refusal> {
    let (sender, receiver) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("mm-views".into())
        .spawn(move || {
            for job in receiver {
                match job {
                    Job::Serve(view) => {
                        if let Some(view) = view.upgrade() {
                            view.serve();
                        }
                    }
                    Job::Settle(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
        .map_err(|_| Refusal::storage("no thread could be started for views"))?;
    Ok(sender)
}

/// The rows to hold for a window: whole pages, from the page before it to the page after it.
pub(crate) fn held_range(first: u32, count: u32, total: u32, page: u32) -> (u32, u32) {
    let first = first.min(total);
    let end = first.saturating_add(count).min(total);
    let start = (first / page).saturating_sub(1) * page;
    let stop = (end.div_ceil(page).saturating_add(1)).saturating_mul(page).min(total);
    (start.min(stop), stop)
}

/// The parts of `wanted` that are not in `held`.
pub(crate) fn missing(wanted: (u32, u32), held: (u32, u32)) -> Vec<(u32, u32)> {
    let (lo, hi) = wanted;
    let (old_lo, old_hi) = held;
    if lo >= hi {
        return Vec::new();
    }
    if old_lo >= old_hi || hi <= old_lo || lo >= old_hi {
        return vec![(lo, hi)];
    }
    let mut parts = Vec::new();
    if lo < old_lo {
        parts.push((lo, old_lo));
    }
    if hi > old_hi {
        parts.push((old_hi, hi));
    }
    parts
}

fn shown(row: ListRow) -> MessageRow {
    let sender = match (row.from_name, row.from_addr) {
        (Some(name), _) if !name.trim().is_empty() => name.trim().to_owned(),
        (_, Some(addr)) => addr.trim().to_owned(),
        _ => String::new(),
    };
    MessageRow {
        key: row.key,
        sender,
        subject: row.subject.unwrap_or_default(),
        snippet: row.snippet.as_deref().map(snippet).unwrap_or_default(),
        date: row.ts.unwrap_or(0),
        unread: !row.seen,
        flagged: row.flagged,
        attachment: row.has_attach,
    }
}

/// The text a list shows: whitespace folded to single spaces, cut at a character boundary.
fn snippet(text: &str) -> String {
    let mut out = String::with_capacity(SNIPPET_CHARS + 4);
    let mut chars = 0;
    for word in text.split_whitespace() {
        if chars > 0 {
            out.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars == SNIPPET_CHARS {
                return out;
            }
            out.push(c);
            chars += 1;
        }
        if chars >= SNIPPET_CHARS {
            return out;
        }
    }
    out
}

#[cfg(test)]
mod tests;
