//! Tidy's runs as the brief's strip reads them: the newest run a person can still take back, and what it filed. A run
//! is a group on the undo stack, named for its day. And what a run that goes by itself may file, with no I/O: what the
//! brief's Tidy offers, of what is still in an Inbox, and never what a person has already taken back.

use std::collections::HashSet;
use std::fmt;

use mm_kernel::RowName;
use mm_kernel::errors::Fault;
use serde_json::{Value, json};

use crate::listing;
use crate::ports::Row;

/// A run's undo group: `tidy-` and the local day it ran on.
pub const PREFIX: &str = "tidy-";
/// Local: not before someone's day has started.
pub const FIRST_HOUR: i64 = 6;
/// As many as the brief's list holds.
pub const READS: i64 = 400;

pub fn is_run(group: Option<&str>) -> bool {
    group.is_some_and(|g| g.starts_with(PREFIX))
}

/// A run's undo group, which is also its request's name: `tidy-<local day>`.
pub fn group_of(day: &str) -> String {
    format!("{PREFIX}{day}")
}

/// Each message whose archive an Undo took back, as (account, Message-ID).
pub type TakenBack = HashSet<(String, Option<String>)>;

/// Whether a digest row is one a run may file: in an Inbox, with a key and a uid, not taken back, and what the brief's
/// Tidy offers (`listing::asks`).
pub fn takes(row: &Row, taken_back: &TakenBack) -> bool {
    let text = |name: &str| row.get(name).and_then(Value::as_str);
    let present = |name: &str| row.get(name).is_some_and(|v| !v.is_null());
    let account = text("account").unwrap_or_default().to_owned();
    text("folder") == Some(crate::lists::INBOX)
        && present("message_key")
        && present("uid")
        && !taken_back.contains(&(account, text("message_id").map(str::to_owned)))
        && listing::asks(row).safe_to_file
}

/// What a run reads of the change queue's log.
pub trait TidyLog: Send + Sync + fmt::Debug {
    /// Whether any command was accepted for the request of this name.
    fn ran_under(&self, request: &str) -> Result<bool, Fault>;
    /// Each message whose archive an Undo took back, for as long as the log keeps it: it stays where a person put it.
    fn archives_undone(&self) -> Result<TakenBack, Fault>;
}

/// How a run files what it picked (`Filing::file_rows_now`): archived as one, under `group`, which also names its
/// request. Filing none of it is a fault.
pub trait RunFiling: Send + Sync + fmt::Debug {
    fn archive(&self, rows: &[RowName], group: &str) -> Result<(), Fault>;
}

/// `GET /api/tidy`: the newest run on the undo `stack` (`Undo::entries`, the oldest first), by its group, and what it
/// filed, the last first, as its undo entry names it. With an Undo of it, or once it has aged off the stack, there is
/// none.
pub fn latest(stack: &[Value]) -> Value {
    let group = |entry: &Value| entry.get("group").and_then(Value::as_str).map(str::to_owned);
    let Some((group, run)) =
        stack.iter().rev().map(|entry| (group(entry), entry)).find(|(group, _)| is_run(group.as_deref()))
    else {
        return json!({"ok": true, "group": null, "filed": 0, "items": []});
    };
    let filed = run.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let items: Vec<Value> =
        filed.iter().rev().map(|one| json!({"subject": one.get("subject"), "who": one.get("who")})).collect();
    json!({"ok": true, "group": group, "filed": items.len(), "items": items})
}
