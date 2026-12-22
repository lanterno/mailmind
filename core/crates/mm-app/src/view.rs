//! A list as a view: the core holds the order, the shell holds only the rows near the screen.
//!
//! A list opens with the rows its shell shows first, and the shell says which it shows from then on (`show`): each is
//! answered with a `ViewBatch`, the rows the shell does not have yet and the range it should keep. Rows load a page at
//! a time, with one page kept on each side, so a scroll of a few rows is answered with nothing and a shell's memory
//! does not grow with the mailbox.
//!
//! A list that changes under its view (mail landed, or was filed, read or starred) is told so with `changed`: the view
//! reads the window it holds again and answers only what moved. The rows the shell holds that the list still holds as
//! they were keep their places or move to new ones (`ViewBatch::moved`), and only the rows it lacks now are sent.
//!
//! A view is a plain value: it reads its rows on the caller's thread, and whoever holds it lets one call in at a time.
//! It takes the shell to hold every row it was answered, so a shell that lost an answer opens its list again.

use serde::{Deserialize, Serialize};

use crate::list::RowsShown;
use crate::row::MessageRow;

/// Rows a view loads at a time, and keeps on each side of what is visible, as Signal's lists do.
pub const PAGE: u32 = 50;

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

/// Where a view's rows come from, by their place in the list: a session's from its store, in the order it took as the
/// list opened, and the server's as its use cases read them.
pub trait RowSource {
    type Row: Clone + PartialEq;
    /// Why rows couldn't be read, in the words of whoever reads them.
    type Refused;

    /// The rows from `start` up to `end`, one a place, which the view has held to the list's total.
    fn rows(&self, start: u32, end: u32) -> Result<Vec<Self::Row>, Self::Refused>;
}

/// A view as it opens, and the rows its shell is to hold first.
pub type OpenedView<S> = (ListView<S>, ViewBatch<<S as RowSource>::Row>);

/// An open list: how many rows it has, where they are read from, and what the shell holds of it.
pub struct ListView<S: RowSource> {
    total: u32,
    source: S,
    /// The window last shown, where the view holds the list again once it changes.
    shown: RowsShown,
    /// The places the shell holds, from the first up to the last, and the rows there as they were sent, one a place
    /// (none where its source gave fewer than it was asked for).
    held: (u32, u32),
    rows: Vec<Option<S::Row>>,
}

impl<S: RowSource> std::fmt::Debug for ListView<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListView").field("total", &self.total).field("held", &self.held).finish_non_exhaustive()
    }
}

impl<S: RowSource> ListView<S> {
    /// A list of `total` rows read from `source`, opened with `shown` on the screen.
    pub fn open(total: u32, source: S, shown: RowsShown) -> Result<OpenedView<S>, S::Refused> {
        let mut view = ListView { total, source, shown, held: (0, 0), rows: Vec::new() };
        let batch = view.hold(held_range(shown, total))?;
        Ok((view, batch))
    }

    /// Where the list is read from now.
    pub fn source(&self) -> &S {
        &self.source
    }

    /// The shell shows `shown`: the rows it lacks of what it is to hold, or none where it lacks none. Where they can't
    /// be read it holds what it held, and the same window asks for them again.
    pub fn show(&mut self, shown: RowsShown) -> Result<Option<ViewBatch<S::Row>>, S::Refused> {
        self.shown = shown;
        let wanted = held_range(shown, self.total);
        if wanted == self.held { Ok(None) } else { self.hold(wanted).map(Some) }
    }

    /// The list changed: it holds `total` rows now, read from `source`. The view reads the rows it holds again, at the
    /// places of the window last shown, and answers what moved: the rows the shell holds that the list still holds as
    /// they were (`ViewBatch::moved`), and those it lacks now; none where the list is as it was. Where the rows can't
    /// be read the view stays as it was.
    pub fn changed(&mut self, total: u32, source: S) -> Result<Option<ViewBatch<S::Row>>, S::Refused> {
        let wanted = held_range(self.shown, total);
        let now = if wanted.0 < wanted.1 { source.rows(wanted.0, wanted.1)? } else { Vec::new() };
        let (moved, ranges) = moves(&self.rows, self.held.0, wanted.0, &now);
        let as_it_was = self.total == total
            && self.held == wanted
            && ranges.is_empty()
            && moved.iter().all(|run| run.from == run.to);
        self.source = source;
        if as_it_was {
            return Ok(None);
        }
        (self.total, self.held) = (total, wanted);
        self.rows = now.into_iter().map(Some).collect();
        Ok(Some(self.batch(ranges, Some(moved))))
    }

    /// The shell holds `wanted` from here on: the batch that brings it the rows it lacks of them.
    fn hold(&mut self, wanted: (u32, u32)) -> Result<ViewBatch<S::Row>, S::Refused> {
        let mut ranges = Vec::new();
        for (start, end) in missing(wanted, self.held) {
            ranges.push(RowRange { first: start, rows: self.source.rows(start, end)? });
        }
        self.rows = kept(std::mem::take(&mut self.rows), self.held.0, wanted, &ranges);
        self.held = wanted;
        Ok(self.batch(ranges, None))
    }

    fn batch(&self, ranges: Vec<RowRange<S::Row>>, moved: Option<Vec<Moved>>) -> ViewBatch<S::Row> {
        let (first, end) = self.held;
        ViewBatch { total: self.total, held_first: first, held_count: end - first, ranges, moved }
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
fn moves<R: Clone + PartialEq>(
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

/// The rows to hold for a window: whole pages, from the page before it to the page after it.
fn held_range(shown: RowsShown, total: u32) -> (u32, u32) {
    let first = shown.first.min(total);
    let end = first.saturating_add(shown.count).min(total);
    let start = (first / PAGE).saturating_sub(1) * PAGE;
    let stop = (end.div_ceil(PAGE).saturating_add(1)).saturating_mul(PAGE).min(total);
    (start.min(stop), stop)
}

/// The parts of `wanted` that are not in `held`.
fn missing(wanted: (u32, u32), held: (u32, u32)) -> Vec<(u32, u32)> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn held(first: u32, count: u32, total: u32) -> (u32, u32) {
        held_range(RowsShown { first, count }, total)
    }

    #[test]
    fn a_window_is_held_with_a_page_on_each_side() {
        assert_eq!(held(0, 20, 1000), (0, 100));
        assert_eq!(held(120, 20, 1000), (50, 200));
        assert_eq!(held(990, 20, 1000), (900, 1000));
        assert_eq!(held(0, 20, 0), (0, 0));
        assert_eq!(held(5000, 20, 1000), (950, 1000));
    }

    #[test]
    fn only_what_the_shell_lacks_is_sent() {
        assert_eq!(missing((0, 100), (0, 0)), vec![(0, 100)]);
        assert_eq!(missing((50, 200), (0, 100)), vec![(100, 200)]);
        assert_eq!(missing((0, 100), (50, 200)), vec![(0, 50)]);
        assert_eq!(missing((0, 300), (100, 200)), vec![(0, 100), (200, 300)]);
        assert_eq!(missing((500, 600), (0, 100)), vec![(500, 600)]);
        assert_eq!(missing((50, 100), (0, 200)), Vec::<(u32, u32)>::new());
    }
}
