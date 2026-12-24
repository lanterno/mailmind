//! Finding mail by what a person types: every result in the order a list shows them, one a message, and each as it
//! stands when a window of the list is read.

use std::collections::HashMap;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::isoformat::Wall;
use mm_kernel::seams::Clock;
use mm_kernel::zone::{self, Zone};
use mm_kernel::{MessageCopy, relative, when};

use crate::ports::{Apart, FolderRoles, Found, SearchIndex, Searched};
use crate::query::QuerySpec;

pub const NO_SUBJECT: &str = "(no subject)";

/// A search shown as a list of its own kind. It is of the mail kept, as a folder's list is: what was deleted or is junk
/// isn't in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// The newsletters still to be read: one archived is done with.
    Feed,
    /// The receipts, wherever they were put away.
    Papertrail,
}

impl Lane {
    fn apart(self) -> Apart {
        Apart { playing: &["trash", "junk"], archived: self == Lane::Feed }
    }
}

/// What a search asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub q: String,
    /// The one account searched; none under every account.
    pub account: Option<String>,
    /// Only this conversation of `account`.
    pub thread: Option<String>,
    pub lane: Option<Lane>,
}

impl Asked {
    fn apart(&self) -> Apart {
        self.lane.map_or_else(Apart::default, Lane::apart)
    }
}

/// The wall-clock time `wall` in `zone`, in seconds since the epoch: how a search places a date written with no zone.
pub fn placed(zone: &dyn Zone, wall: Wall) -> Option<i64> {
    let days = when::days_from_civil(i64::from(wall.year), wall.month, wall.day);
    let local = days * 86_400 + i64::from(wall.hour * 3600 + wall.minute * 60 + wall.second);
    Some(zone::place(zone, local))
}

#[derive(Debug)]
pub struct Search {
    index: Arc<dyn SearchIndex>,
    roles: Arc<dyn FolderRoles>,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
}

impl Search {
    pub fn new(
        index: Arc<dyn SearchIndex>,
        roles: Arc<dyn FolderRoles>,
        clock: Arc<dyn Clock>,
        zone: Arc<dyn Zone>,
    ) -> Search {
        Search { index, roles, clock, zone }
    }

    /// Every result of `want`, whole, in the order its list shows them, as a shell holds a search as a view: the copy
    /// each result shows, by its row number, which stays in the core. A query the index won't take is refused.
    pub fn order(&self, want: &Asked) -> Result<Vec<i64>, Failure> {
        let spec = QuerySpec::parse(&want.q, |wall| placed(&*self.zone, wall));
        Ok(self
            .index
            .search_order(&spec, want.account.as_deref(), want.thread.as_deref(), want.apart(), &*self.roles)?
            .ok_or_else(|| Problem::refused("bad query"))?)
    }

    /// The stored copies of the message whose copy `open` the reader has open, that one first: none where it has gone,
    /// is snoozed or is on its way out.
    pub fn copies_open(&self, open: &MessageCopy) -> Result<Vec<i64>, Fault> {
        let mut copies = self.index.copies(open.key.0)?;
        let Some(at) = copies.iter().position(|(_, folder, uid)| *folder == open.folder && *uid == open.uid) else {
            return Ok(Vec::new());
        };
        copies.swap(0, at);
        Ok(copies.into_iter().map(|(pk, _, _)| pk).collect())
    }

    /// The results of `want` at `pks`, a part of its `order`, each the copy as it stands now and how long ago it came.
    /// Not found where `want` no longer finds one of them (filed off where it looks, no longer what it asks for, or on
    /// its way out): the search has changed since its order was taken, and is taken again. `open`, the copy open in the
    /// reader where the order holds it though `want` no longer finds it (`holding`), is read as it is.
    pub fn placed(&self, want: &Asked, pks: &[i64], open: Option<i64>) -> Result<Vec<Listed>, Failure> {
        let spec = QuerySpec::parse(&want.q, |wall| placed(&*self.zone, wall));
        let (account, thread) = (want.account.as_deref(), want.thread.as_deref());
        let at = Searched { account, thread, apart: want.apart(), roles: &*self.roles };
        let now = self.clock.now();
        let mut found = self.index.found(&spec, &at, pks)?.ok_or_else(|| Problem::refused("bad query"))?;
        if let Some(open) = open
            && let Some(place) = pks.iter().position(|pk| *pk == open)
            && let Some(row @ None) = found.get_mut(place)
        {
            let anywhere = Searched { account: None, thread: None, apart: Apart::default(), roles: &*self.roles };
            *row = self.index.found(&QuerySpec::default(), &anywhere, &[open])?.and_then(|mut rows| rows.pop()?);
        }
        found
            .into_iter()
            .map(|row| match row {
                Some(found) => {
                    Ok(Listed { when: relative::rel_time(found.date_iso.as_deref(), now, &*self.zone), found })
                }
                None => Err(Problem::not_found("This list has changed since it opened.").into()),
            })
            .collect()
    }
}

/// The order `now` with the copy open in the reader held where it stood, and that copy where the search itself no longer
/// finds it: `was` is the order as it was last taken, and `copies` the stored copies of the open message, the one open
/// first. It stands after what stood before it and is still found, and in place of another copy of its message the
/// search shows now, as a message is one result. Where it wasn't among the results, or is found, `now` stands.
pub fn holding(mut now: Vec<i64>, was: &[i64], copies: &[i64]) -> (Vec<i64>, Option<i64>) {
    let Some((open, others)) = copies.split_first() else { return (now, None) };
    let Some(stood) = was.iter().position(|pk| pk == open) else { return (now, None) };
    if now.contains(open) {
        return (now, None);
    }
    now.retain(|pk| !others.contains(pk));
    let places: HashMap<i64, usize> = now.iter().enumerate().map(|(at, pk)| (*pk, at)).collect();
    let after = was.iter().take(stood).rev().find_map(|pk| places.get(pk));
    now.insert(after.map_or(0, |at| at + 1), *open);
    (now, Some(*open))
}

/// A search's result as a list shows it: the copy found, and how long ago it came, in the person's zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub found: Found,
    pub when: String,
}

/// The first `n` characters.
pub(crate) fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}
