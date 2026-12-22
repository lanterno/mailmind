//! Finding mail by what a person types: what a request asks, one result a message, and a page of them as the list
//! shows each.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::isoformat::Wall;
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::zone::{self, Zone};
use mm_kernel::{relative, verdict, when};
use serde_json::{Map, Value, json};

use crate::ports::{AccountNames, FolderRoles, Found, SearchIndex, Searched};
use crate::query::QuerySpec;

pub const NO_SUBJECT: &str = "(no subject)";
/// The folders a lane's list leaves out, by the part they play: a lane is the mail kept, as a folder's list is, and
/// what was deleted or is junk isn't.
pub const LANE_LEAVES_OUT: [&str; 2] = ["trash", "junk"];

/// What a request asks once something is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub q: String,
    pub scope: String,
    /// The one account searched: None under every account, whichever the request named.
    pub account: Option<String>,
    pub limit: i64,
    pub offset: i64,
    /// Only this conversation of `account`.
    pub thread: Option<String>,
    /// A lane's list (Feed, Paper trail), which leaves out the Trash and Junk.
    pub lane: bool,
}

impl Asked {
    /// What a request asks, its limit and offset as given (80 and 0 where it gives none): a limit is held to 1 to
    /// 200 and an offset to 0 and up.
    pub fn new(
        q: &str,
        scope: Option<&str>,
        account: Option<&str>,
        limit: i64,
        offset: i64,
        thread: Option<&str>,
        lane: Option<&str>,
    ) -> Asked {
        let scope = scope.unwrap_or("account").to_owned();
        Asked {
            q: q.to_owned(),
            account: if scope == "all" { None } else { account.map(str::to_owned) },
            scope,
            limit: limit.clamp(1, 200),
            offset: offset.max(0),
            thread: thread.filter(|t| !t.is_empty()).map(str::to_owned),
            lane: lane.is_some_and(|l| !l.is_empty()),
        }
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
    accounts: Arc<dyn AccountNames>,
    roles: Arc<dyn FolderRoles>,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
}

impl Search {
    pub fn new(
        index: Arc<dyn SearchIndex>,
        accounts: Arc<dyn AccountNames>,
        roles: Arc<dyn FolderRoles>,
        clock: Arc<dyn Clock>,
        zone: Arc<dyn Zone>,
    ) -> Search {
        Search { index, accounts, roles, clock, zone }
    }

    /// The answer with nothing typed.
    pub fn nothing_asked() -> Value {
        json!({"ok": true, "query": "", "items": [], "total": 0, "has_more": false})
    }

    /// A page of what the query finds. A query the index won't take is refused.
    pub fn answer(&self, want: &Asked) -> Result<Value, Failure> {
        let spec = QuerySpec::parse(&want.q, |wall| placed(&*self.zone, wall));
        let aliases = self.accounts.aliases()?;
        let apart: &[&str] = if want.lane { &LANE_LEAVES_OUT } else { &[] };
        let rows = self
            .index
            .search(
                &spec,
                want.account.as_deref(),
                want.limit,
                want.offset,
                want.thread.as_deref(),
                apart,
                &*self.roles,
            )?
            .ok_or_else(|| Problem::refused("bad query"))?;
        let now = self.clock.now();
        let limit = usize::try_from(want.limit).unwrap_or(0);
        let items: Vec<Value> = rows.iter().take(limit).map(|r| hit(r, &aliases, now, &*self.zone)).collect();
        Ok(json!({
            "ok": true,
            "query": want.q,
            "scope": want.scope,
            "items": items,
            "offset": want.offset,
            "has_more": rows.len() > limit,
            "generated": when::iso(now),
        }))
    }

    /// Every result of `want`, whole, in the order its pages list them, as a shell holds a search as a view (#90): the
    /// copy each result shows, by its row number, which stays in the core. Its limit and offset are not read. A query
    /// the index won't take is refused, as its page is.
    pub fn order(&self, want: &Asked) -> Result<Vec<i64>, Failure> {
        let spec = QuerySpec::parse(&want.q, |wall| placed(&*self.zone, wall));
        let apart: &[&str] = if want.lane { &LANE_LEAVES_OUT } else { &[] };
        Ok(self
            .index
            .search_order(&spec, want.account.as_deref(), want.thread.as_deref(), apart, &*self.roles)?
            .ok_or_else(|| Problem::refused("bad query"))?)
    }

    /// The stored copies of the message whose copy at `uid` in `folder` is open in the reader, that one first: none where
    /// it has gone, is snoozed or is on its way out.
    pub fn copies_open(&self, key: i64, folder: &str, uid: i64) -> Result<Vec<i64>, Fault> {
        let mut copies = self.index.copies(key)?;
        let Some(at) = copies.iter().position(|(_, f, u)| f == folder && *u == uid) else { return Ok(Vec::new()) };
        copies.swap(0, at);
        Ok(copies.into_iter().map(|(pk, _, _)| pk).collect())
    }

    /// The results of `want` at `pks`, a part of its `order`, each the copy as it stands now and how long ago it came,
    /// as its page says it. Not found where `want` no longer finds one of them (filed off where it looks, no longer what
    /// it asks for, or on its way out): the search has changed since its order was taken, and is taken again. `open`, the
    /// copy open in the reader where the order holds it though `want` no longer finds it (`holding`), is read as it is.
    pub fn placed(&self, want: &Asked, pks: &[i64], open: Option<i64>) -> Result<Vec<Listed>, Failure> {
        let spec = QuerySpec::parse(&want.q, |wall| placed(&*self.zone, wall));
        let apart: &[&str] = if want.lane { &LANE_LEAVES_OUT } else { &[] };
        let at =
            Searched { account: want.account.as_deref(), thread: want.thread.as_deref(), apart, roles: &*self.roles };
        let now = self.clock.now();
        let mut found = self.index.found(&spec, &at, pks)?.ok_or_else(|| Problem::refused("bad query"))?;
        if let Some(open) = open
            && let Some(place) = pks.iter().position(|pk| *pk == open)
            && let Some(row @ None) = found.get_mut(place)
        {
            let anywhere = Searched { account: None, thread: None, apart: &[], roles: &*self.roles };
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

/// A search's result as a list shows it: the copy found, and how long ago it came as its page says it, in the person's
/// zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub found: Found,
    pub when: String,
}

/// The first `n` characters.
pub(crate) fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// A result as the list shows it.
pub fn hit(r: &Found, aliases: &BTreeMap<String, Option<String>>, now: Moment, zone: &dyn Zone) -> Value {
    fn text(v: &Option<String>) -> Option<&str> {
        v.as_deref().filter(|s| !s.is_empty())
    }
    let mut row = Map::new();
    row.insert("key".into(), json!(r.key));
    row.insert("account".into(), json!(r.account));
    row.insert("folder".into(), json!(r.folder));
    row.insert("uid".into(), json!(r.uid));
    row.insert("alias".into(), json!(aliases.get(&r.account).cloned().flatten()));
    row.insert("from_name".into(), json!(text(&r.from_name).or(r.from_addr.as_deref())));
    row.insert("from_addr".into(), json!(r.from_addr));
    for (name, value) in mm_kernel::addressees::listed(r.recipients.as_deref()) {
        row.insert(name.into(), value);
    }
    row.insert("subject".into(), json!(text(&r.subject).unwrap_or(NO_SUBJECT)));
    row.insert("when".into(), json!(relative::rel_time(r.date_iso.as_deref(), now, zone)));
    row.insert("date".into(), json!(cut(r.date_iso.as_deref().unwrap_or_default(), 10)));
    row.insert("snippet".into(), json!(cut(r.snippet.as_deref().unwrap_or_default(), 200)));
    row.insert("seen".into(), json!(r.seen));
    row.insert("flagged".into(), json!(r.flagged));
    row.insert("has_attach".into(), json!(r.has_attach));
    row.insert("is_junk".into(), json!(r.is_junk));
    row.insert("bucket".into(), json!(r.bucket));
    row.insert("thread_id".into(), json!(r.thread_id));
    row.insert("importance".into(), json!(r.importance));
    row.insert("action".into(), json!(r.action));
    verdict::answers(&mut row, r.importance, r.category.as_deref(), r.action.as_deref(), r.is_junk);
    Value::Object(row)
}

/// One result a message, out of rows in the order to show with the copy to show first: after `offset` of them, up
/// to one more than `limit`. A row with no key is a message of its own.
pub fn first_copies(rows: impl IntoIterator<Item = Found>, limit: i64, offset: i64) -> Vec<Found> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in rows {
        let key = r.key.filter(|k| *k != 0).unwrap_or(-r.pk);
        if seen.insert(key) {
            if seen.len() as i64 > offset {
                out.push(r);
            }
            if out.len() as i64 > limit {
                break;
            }
        }
    }
    out
}
