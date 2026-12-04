//! What the outbox tray lists: the recent sends, each as the page sees it (`listed`), the saves that should have
//! reached their server by now and haven't (`waiting`), and every save not on its server yet, due or not; and, for
//! `/api/debug/health`, the sends in each state and the saves waiting, counted.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::seams::Clock;
use serde_json::{Value, json};

use crate::ports::{Row, StoredOutbox};

/// The tray names a save this many seconds overdue.
pub const WAITING_AFTER: i64 = 30;
/// Said of a send that went out and whose copy in Sent is still to be saved.
pub const SENT_COPY_PENDING: &str = "Delivered; its copy in Sent is still to be saved";
/// Said of a send that went out and whose copy in Sent couldn't be saved.
pub const SENT_COPY_FAILED: &str = "Delivered, but its copy couldn't be saved in Sent";

/// A queued send waits for a time a person chose (`SCHEDULED`) or to try again (`BACKOFF`).
const SCHEDULED: &str = "scheduled";
const BACKOFF: &str = "backoff";

/// A column as stored, null when the row hasn't it.
fn col<'a>(r: &'a Row, name: &str) -> &'a Value {
    r.get(name).unwrap_or(&Value::Null)
}

/// Whether a stored value counts as set: not null, false, zero, or an empty text, list or object.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The value where it is set, else `fallback`.
fn or(v: &Value, fallback: Value) -> Value {
    if truthy(v) { v.clone() } else { fallback }
}

/// A send as the outbox lists it: one that went out is sent, or in error when its copy in Sent couldn't be saved; a
/// queued one says what it waits for.
pub fn listed(r: &Row) -> Value {
    let recipients = match col(r, "recipients") {
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        _ => None,
    };
    let recipients = match recipients {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    let named = |field: &str| recipients.get(field).cloned().unwrap_or_else(|| json!([]));
    let bcc_count = match recipients.get("bcc") {
        Some(Value::Array(bcc)) => bcc.len(),
        Some(Value::Object(bcc)) => bcc.len(),
        Some(Value::String(bcc)) => bcc.chars().count(),
        _ => 0,
    };
    let (mut state, mut error) = (col(r, "state").clone(), col(r, "last_error").clone());
    let delivered = truthy(col(r, "delivered"));
    if delivered && state.as_str() != Some("sent") {
        if truthy(col(r, "sent_appended")) {
            (state, error) = (json!("sent"), Value::Null);
        } else if state.as_str() == Some("error") {
            error = json!(SENT_COPY_FAILED);
        } else {
            (state, error) = (json!("sent"), json!(SENT_COPY_PENDING));
        }
    }
    let waiting = if state.as_str() == Some("queued") { col(r, "wait_kind").as_str() } else { None };
    let unsure = col(r, "state").as_str() == Some("error") && truthy(col(r, "wire_begun")) && !delivered;
    json!({
        "id": col(r, "id"),
        "account": col(r, "account"),
        "subject": or(col(r, "subject"), json!("(no subject)")),
        "to": named("to"),
        "cc": named("cc"),
        "bcc_count": bcc_count,
        "state": state,
        "attempts": col(r, "attempts"),
        "error": error,
        "unsure": unsure,
        "created_at": col(r, "created_at"),
        "sent_at": col(r, "sent_at"),
        "next_attempt_at": or(col(r, "next_attempt_at"), json!(0)),
        "scheduled": waiting == Some(SCHEDULED),
        "retrying": waiting == Some(BACKOFF),
        // The draft it goes from, which it supersedes once it has gone: a shell knows the draft by this.
        "draft_id": col(r, "draft_id"),
    })
}

/// A save the tray names: `kept` when a read-only process kept it on this Mac, where it stays until it is saved again
/// in a full run.
pub fn waiting(r: &Row) -> Value {
    json!({
        "id": col(r, "draft_id"),
        "account": col(r, "account"),
        "subject": or(col(r, "subject"), json!("")),
        "saved_at": col(r, "saved_at"),
        "attempts": col(r, "attempts"),
        "discarding": truthy(col(r, "discard")),
        "kept": col(r, "due_at").as_i64() == Some(crate::draft_journal::KEPT_HERE),
    })
}

/// Saves from before this should have reached their server: with no push job running (read-only), every one should.
pub fn overdue_since(now: i64, pushing: bool) -> i64 {
    now - if pushing { WAITING_AFTER } else { 0 }
}

pub struct Outbox {
    stored: Arc<dyn StoredOutbox>,
    clock: Arc<dyn Clock>,
    /// Whether this process writes to a mail server, and so pushes saves.
    pushing: bool,
}

impl fmt::Debug for Outbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outbox").field("pushing", &self.pushing).finish_non_exhaustive()
    }
}

impl Outbox {
    pub fn new(stored: Arc<dyn StoredOutbox>, clock: Arc<dyn Clock>, pushing: bool) -> Outbox {
        Outbox { stored, clock, pushing }
    }

    /// The tray: the newest `limit` sends, the saves that should have reached their server by now (`drafts`), and
    /// every save not on its server yet (`unpushed_drafts`): one made in the last minute too, which waits for its push
    /// (`PUSH_EVERY`), as removing an account warns of what only this Mac holds. Neither names a draft whose send is
    /// queued or going.
    pub fn tray(&self, limit: i64) -> Result<Value, Fault> {
        let items: Vec<Value> = self.stored.recent(limit)?.iter().map(listed).collect();
        let before = overdue_since(self.clock.now().whole_seconds(), self.pushing);
        let drafts: Vec<Value> = self.stored.overdue(before)?.iter().map(waiting).collect();
        // Every save is due by the end of time, so this is each the journal holds.
        let unpushed: Vec<Value> = self.stored.overdue(i64::MAX)?.iter().map(waiting).collect();
        Ok(json!({"ok": true, "items": items, "drafts": drafts, "unpushed_drafts": unpushed}))
    }

    /// How many sends stand in each state, sent ones too: what `/api/debug/health` shows.
    pub fn counts(&self) -> Result<BTreeMap<String, i64>, Fault> {
        self.stored.counts()
    }

    /// How many saves the tray names: those that should have reached their server by now.
    pub fn drafts_waiting(&self) -> Result<usize, Fault> {
        let before = overdue_since(self.clock.now().whole_seconds(), self.pushing);
        Ok(self.stored.overdue(before)?.len())
    }
}
