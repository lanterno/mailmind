//! The message list as a view: the core holds the order, the shell holds only the rows near the screen.
//!
//! A shell says which rows are visible with `set_visible`. The core answers with a `ViewBatch` holding the rows
//! the shell does not have yet, and the range it should keep. Rows load a page at a time, with one page kept on
//! each side, so a scroll of a few rows sends nothing and a shell's memory does not grow with the mailbox.
//! Calls that arrive faster than the core can answer collapse into one: only the latest window is served.
//!
//! A list that changes under its view (mail landed, or was filed, read or starred) is told so with `changed`: the view
//! reads the window it holds again and sends only what moved. The rows the shell holds that the list still holds as
//! they were keep their places or move to new ones (`ViewBatch::moved`), and only the rows it lacks now are sent.

use std::sync::{Arc, Mutex, Weak, mpsc};

use mm_discovery::ports::Found;
use mm_kernel::addressees::FIRST as SENT_TO;
use mm_kernel::{MessageKey, Refusal};
use mm_mailbox::listing::{self, SNIPPET_CHARS};
use mm_mailbox::ports::Row;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Inner, Job, Runner, lock};

/// Which messages a list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ListQuery {
    /// The accounts whose mail is merged into the list.
    pub accounts: Vec<String>,
    pub folder: String,
}

/// One row as a list shows it, in every shell: the page's lists (`mm-server`'s views) and a session's own alike. What
/// every platform would have to agree on is decided here: which copy the row is, which name stands for the sender,
/// how much of the text shows, and what the AI's verdict asks of the person. A row of a list grouped by conversation
/// is its latest message, with what the rest of the conversation adds up to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MessageRow {
    pub key: MessageKey,
    /// The copy the row is: the account it is in, its folder there and its uid in that folder. With the key, they
    /// name it to the server.
    pub account: String,
    pub folder: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub uid: i64,
    /// The name its sender wrote, or their address where they wrote none.
    pub sender: String,
    /// The sender's address; empty where it has none.
    pub sender_address: String,
    /// The first few people its To and Cc name, each once, and how many more: a row of a person's own mail names them.
    pub sent_to: Vec<Addressee>,
    pub sent_to_more: u32,
    /// Empty where it has none.
    pub subject: String,
    pub snippet: String,
    /// Seconds since 1970 UTC; 0 when the message has no date. The shell formats it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub date: i64,
    /// How long ago it came, as the list says it in the person's zone (`12m ago`, `yesterday`, `Oct 05`), or what a
    /// view that isn't a folder says in its place (`wakes tomorrow`, `Sent 3d ago · no reply`, `Reply later`). Empty in
    /// a session's own list, which knows no clock or zone: its shell formats `date`.
    pub when: String,
    /// In a conversation's row, whether any of it is unread, flagged or has a file.
    pub unread: bool,
    pub flagged: bool,
    pub attachment: bool,
    /// Whether it reads as junk.
    pub junk: bool,
    /// The conversation it is in; empty where it is in none.
    pub thread: String,
    /// How many of its conversation the row stands for in this list (1 unless the list is grouped by conversation),
    /// which is what filing the row takes, and how many the conversation holds in every folder, which is what opening
    /// it shows.
    pub count: u32,
    pub thread_count: u32,
    /// What the AI's verdict asks of the person: whether it needs them, and whether it is worth a reply.
    pub needs_you: bool,
    pub reply_worthy: bool,
    /// The next step the AI wrote, and its summary: each empty where it wrote none.
    pub action: String,
    pub summary: String,
    /// The Inbox's bucket the classifier put it in, if it put it in one.
    pub bucket: Option<String>,
}

/// One person a message went to: the name it was written with, if any, and their address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Addressee {
    pub name: Option<String>,
    pub address: String,
}

impl MessageRow {
    /// The row a list shows of `row`, a copy as the Mailbox's lists read it (`mm_store::Store::rows`, or a folder's
    /// list's SQL), with a conversation's sums where the list is `grouped`, and `when` as the list says it. Refused
    /// where the copy has no key.
    pub fn listed(row: &Row, grouped: bool, when: String) -> Result<MessageRow, Refusal> {
        let key = listing::int(row, "message_key").ok_or_else(|| Refusal::storage("a listed message has no key"))?;
        let text = |name: &str| listing::text(row, name).unwrap_or_default();
        let col = |name: &str| listing::col(row, name);
        let yes = |name: &str| listing::truthy(col(name));
        let whole = |name: &str| listing::int(row, name).and_then(|n| u32::try_from(n).ok());
        let sender_address = text("from_addr").trim().to_owned();
        let sender =
            Some(text("from_name").trim()).filter(|name| !name.is_empty()).unwrap_or(&sender_address).to_owned();
        let people = mm_kernel::addressees::people(listing::text(row, "recipients"));
        let sent_to_more = u32::try_from(people.len().saturating_sub(SENT_TO)).unwrap_or(u32::MAX);
        let sent_to = people.into_iter().take(SENT_TO).map(|(name, address)| Addressee { name, address }).collect();
        let [(_, needs_you), (_, reply_worthy), ..] =
            listing::attention(col("importance"), col("category"), col("action"), col("is_junk"));
        let count = if grouped { whole("cnt").unwrap_or(1) } else { 1 };
        Ok(MessageRow {
            key: MessageKey(key),
            account: text("account").to_owned(),
            folder: text("folder").to_owned(),
            uid: listing::int(row, "uid").unwrap_or(0),
            sender,
            sender_address,
            sent_to,
            sent_to_more,
            subject: text("subject").to_owned(),
            snippet: snippet(text("snippet")),
            date: listing::int(row, "ts").unwrap_or(0),
            when,
            unread: if grouped { yes("unread") } else { !yes("seen") },
            flagged: yes(if grouped { "any_flagged" } else { "flagged" }),
            attachment: yes(if grouped { "any_attach" } else { "has_attach" }),
            junk: yes("is_junk"),
            thread: text("thread_id").to_owned(),
            count,
            thread_count: whole("thread_count").filter(|n| *n > 0).unwrap_or(count),
            needs_you,
            reply_worthy,
            action: text("action").trim().to_owned(),
            summary: text("summary").chars().take(listing::SUMMARY_CHARS).collect(),
            bucket: Some(text("bucket")).filter(|bucket| !bucket.is_empty()).map(str::to_owned),
        })
    }

    /// The row a list shows of a search's result (`mm_discovery::search::Search::placed`): a copy of its own, read as
    /// `listed` reads one a folder lists, with `when` as the search's page says it. A result says nothing of its
    /// conversation's size or of the AI's summary, so its row says it stands for itself and shows none. Refused where
    /// the copy has no key.
    pub fn found(found: &Found, when: String) -> Result<MessageRow, Refusal> {
        let mut row = Row::new();
        let mut put = |name: &str, value: Value| _ = row.insert(name.to_owned(), value);
        put("message_key", json!(found.key));
        put("uid", json!(found.uid));
        put("account", json!(found.account));
        put("folder", json!(found.folder));
        put("from_addr", json!(found.from_addr));
        put("from_name", json!(found.from_name));
        put("recipients", json!(found.recipients));
        put("subject", json!(found.subject));
        put("snippet", json!(found.snippet));
        put("ts", json!(found.ts));
        put("seen", json!(found.seen));
        put("flagged", json!(found.flagged));
        put("has_attach", json!(found.has_attach));
        put("is_junk", json!(found.is_junk));
        put("bucket", json!(found.bucket));
        put("thread_id", json!(found.thread_id));
        put("importance", json!(found.importance));
        put("category", json!(found.category));
        put("action", json!(found.action));
        MessageRow::listed(&row, false, when)
    }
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
    /// Set where the list changed under the view (`ListView::changed`): the runs of rows the shell holds that the list
    /// still holds as they were, each from its place before the change to its place now. The shell keeps those, at
    /// their new places, and lets go of every other row it holds before it takes `ranges`. None where the list is as
    /// it was, and the rows the shell holds keep their places.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub moved: Option<Vec<Moved>>,
}

/// Rows a shell holds that a changed list still holds as they were: `count` of them, from place `from` before the
/// change to place `to` after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Moved {
    pub from: u32,
    pub to: u32,
    pub count: u32,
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
    listed: Mutex<Listed<R>>,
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
        f.debug_struct("ListView").field("total", &lock(&self.listed).total).finish_non_exhaustive()
    }
}

/// The list as the view reads it now, and the rows the shell holds of it: one a place of the held range, as they were
/// sent (none where a window was cut short).
struct Listed<R> {
    total: u32,
    source: Arc<dyn RowSource<R>>,
    rows: Vec<Option<R>>,
}

#[derive(Default)]
struct State {
    wanted: Option<(u32, u32)>,
    queued: bool,
    held: (u32, u32),
    sent: bool,
    /// The window last served: where the view holds the list again once it changes.
    shown: Option<(u32, u32)>,
}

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
            .map(|row| match row {
                // A session knows no clock or zone, so its shell says how long ago each came.
                Some(row) => MessageRow::listed(&row, false, String::new()),
                None => Err(Refusal::not_found("a message in this list")),
            })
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

impl<R: Clone + PartialEq + Send + Sync + 'static> ListView<R> {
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
            listed: Mutex::new(Listed { total, source: Arc::from(source), rows: Vec::new() }),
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
        lock(&self.listed).total
    }

    /// The list changed: it holds `total` rows now, read from `source`. The view reads the rows it holds again, at the
    /// places of the window last shown, and sends the shell what moved, on the caller's thread before this returns: the
    /// rows it holds that the list still holds as they were (`ViewBatch::moved`), and those it lacks now. A list as it
    /// was sends nothing. Where the rows can't be read the shell hears the refusal and the view stays as it was.
    pub fn changed(&self, total: u32, source: Box<dyn RowSource<R>>) {
        let _one_at_a_time = lock(&self.serving);
        let source: Arc<dyn RowSource<R>> = Arc::from(source);
        let (held, sent, shown) = {
            let state = lock(&self.state);
            (state.held, state.sent, state.shown)
        };
        if !sent {
            // The shell holds nothing yet: its first window is read from the list as it is now.
            let mut listed = lock(&self.listed);
            (listed.total, listed.source) = (total, source);
            return;
        }
        let (first, count) = shown.unwrap_or((held.0, held.1 - held.0));
        let wanted = held_range(first, count, total, self.page);
        let now = if wanted.0 < wanted.1 {
            match source.rows(wanted.0, wanted.1) {
                Ok(rows) => rows,
                Err(refusal) => return self.observer.on_refusal(refusal),
            }
        } else {
            Vec::new()
        };
        let mut listed = lock(&self.listed);
        let (moved, ranges) = moves(&listed.rows, held.0, wanted.0, &now);
        let same = listed.total == total && wanted == held && ranges.is_empty() && moved.iter().all(|m| m.from == m.to);
        listed.source = source;
        if same {
            return;
        }
        (listed.total, listed.rows) = (total, now.into_iter().map(Some).collect());
        drop(listed);
        lock(&self.state).held = wanted;
        let (held_first, held_count) = (wanted.0, wanted.1 - wanted.0);
        self.observer.on_batch(ViewBatch { total, held_first, held_count, ranges, moved: Some(moved) });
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

impl<R: Clone + PartialEq + Send + Sync + 'static> Served for ListView<R> {
    fn serve(&self) {
        let _one_at_a_time = lock(&self.serving);
        let (first, count, held, sent) = {
            let mut state = lock(&self.state);
            state.queued = false;
            let Some((first, count)) = state.wanted.take() else {
                return;
            };
            state.shown = Some((first, count));
            (first, count, state.held, state.sent)
        };
        let (total, source) = {
            let listed = lock(&self.listed);
            (listed.total, listed.source.clone())
        };
        let wanted = held_range(first, count, total, self.page);
        if sent && wanted == held {
            return;
        }
        let mut ranges = Vec::new();
        for (start, end) in missing(wanted, held) {
            match source.rows(start, end) {
                Ok(rows) => ranges.push(RowRange { first: start, rows }),
                Err(refusal) => return self.observer.on_refusal(refusal),
            }
        }
        {
            let mut listed = lock(&self.listed);
            let was = std::mem::take(&mut listed.rows);
            listed.rows = kept(was, held.0, wanted, &ranges);
        }
        {
            let mut state = lock(&self.state);
            state.held = wanted;
            state.sent = true;
        }
        let batch = ViewBatch { total, held_first: wanted.0, held_count: wanted.1 - wanted.0, ranges, moved: None };
        self.observer.on_batch(batch);
    }
}

/// The rows a shell holds once it takes a batch: those it held from `was_first` that `wanted` still holds, and the
/// batch's `ranges`, one a place of `wanted`.
fn kept<R: Clone>(was: Vec<Option<R>>, was_first: u32, wanted: (u32, u32), ranges: &[RowRange<R>]) -> Vec<Option<R>> {
    let mut rows: Vec<Option<R>> = (wanted.0..wanted.1).map(|_| None).collect();
    let mut put = |place: u32, row: Option<R>| {
        if (wanted.0..wanted.1).contains(&place) {
            rows[(place - wanted.0) as usize] = row;
        }
    };
    for (place, row) in (was_first..).zip(was) {
        put(place, row);
    }
    for range in ranges {
        for (place, row) in (range.first..).zip(&range.rows) {
            put(place, Some(row.clone()));
        }
    }
    rows
}

/// What moved between the rows a shell holds (`was`, from place `was_first`) and the rows the list holds now (`now`,
/// from place `first`): the runs of rows it holds that are among them as they were, from their old places to their
/// new ones, and the rows it lacks. A row held matches one row now at most. Each row now is looked for first where the
/// run before it would put it, so a list that only moved by a few rows is matched in one pass.
pub(crate) fn moves<R: Clone + PartialEq>(
    was: &[Option<R>],
    was_first: u32,
    first: u32,
    now: &[R],
) -> (Vec<Moved>, Vec<RowRange<R>>) {
    let mut used = vec![false; was.len()];
    let mut moved: Vec<Moved> = Vec::new();
    let mut ranges: Vec<RowRange<R>> = Vec::new();
    // Where the row before was held, less where it is now: the next row is looked for one on from there.
    let mut shift = i64::from(first) - i64::from(was_first);
    for ((place, row), at) in (first..).zip(now).zip(0_i64..) {
        let is = |i: usize| !used[i] && was[i].as_ref() == Some(row);
        let guess = usize::try_from(at + shift).ok().filter(|&i| i < was.len());
        let found = guess.filter(|&i| is(i)).or_else(|| (0..was.len()).find(|&i| is(i)));
        let Some(i) = found else {
            match ranges.last_mut() {
                Some(range) if u64::from(range.first) + range.rows.len() as u64 == u64::from(place) => {
                    range.rows.push(row.clone());
                }
                _ => ranges.push(RowRange { first: place, rows: vec![row.clone()] }),
            }
            continue;
        };
        used[i] = true;
        let index = i64::try_from(i).unwrap_or(i64::MAX);
        shift = index - at;
        let from = was_first.saturating_add(u32::try_from(i).unwrap_or(u32::MAX));
        match moved.last_mut() {
            Some(run) if run.from + run.count == from && run.to + run.count == place => run.count += 1,
            _ => moved.push(Moved { from, to: place, count: 1 }),
        }
    }
    (moved, ranges)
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

/// The text a list shows: whitespace folded to single spaces, cut at a character boundary at the length the Mailbox's
/// own list rows are cut to (`listing::SNIPPET_CHARS`), so a copy's snippet reads the same in every list.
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
