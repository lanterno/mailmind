//! How a stored row is read for a list: its columns, what the AI's verdict on it asks, the words a view says in place
//! of when mail came (Snoozed, Waiting, Reply Later), and a conversation's messages as it opens. What a list's row
//! shows is made from these (`mm_app::MessageRow`). Nothing here reads a clock: the use case says what time it is.
//!
//! A row comes as the query gave it, each column by name; a column a query didn't ask for reads as null, and a value
//! SQLite held that is null, 0 or empty counts as unset (`truthy`).

use mm_kernel::relative::{ago, rel_time, rel_time_future};
use mm_kernel::seams::Moment;
use mm_kernel::verdict::Asks;
use mm_kernel::zone::Zone;
use serde_json::{Map, Value, json};

use crate::ports::Row;

pub const SNIPPET_CHARS: usize = 200;
pub const SUMMARY_CHARS: usize = 300;

static NULL: Value = Value::Null;

/// Column `name` of `r`, null when the query didn't ask for it.
pub fn col<'a>(r: &'a Row, name: &str) -> &'a Value {
    r.get(name).unwrap_or(&NULL)
}

/// Whether a value holds anything: null, false, 0, "", an empty list and an empty object don't.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `a or b`.
pub fn or(a: &Value, b: Value) -> Value {
    if truthy(a) { a.clone() } else { b }
}

/// A column's text, None for null or a value that isn't text.
pub fn text<'a>(r: &'a Row, name: &str) -> Option<&'a str> {
    col(r, name).as_str()
}

/// `(r[name] or "")[:chars]`.
fn cut(r: &Row, name: &str, chars: usize) -> Value {
    match col(r, name) {
        Value::String(s) => Value::String(s.chars().take(chars).collect()),
        v if !truthy(v) => Value::String(String::new()),
        other => other.clone(),
    }
}

fn flag(r: &Row, name: &str) -> Value {
    Value::Bool(truthy(col(r, name)))
}

/// An integer column: a number without its fraction, or text that writes a whole one. None for null or what isn't one.
pub fn int(r: &Row, name: &str) -> Option<i64> {
    match col(r, name) {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => mm_kernel::text::strip(s).parse().ok(),
        _ => None,
    }
}

/// What the AI's verdict on the message of row `r` asks of you.
pub fn asks(r: &Row) -> Asks {
    Asks::of(int(r, "importance"), text(r, "category"), text(r, "action"), truthy(col(r, "is_junk")))
}

/// Which copy this is, who it is from and whom it went to, which names a row of a person's own mail.
fn who(r: &Row) -> Map<String, Value> {
    let mut it = Map::new();
    it.insert("key".into(), col(r, "message_key").clone());
    it.insert("folder".into(), col(r, "folder").clone());
    it.insert("uid".into(), col(r, "uid").clone());
    it.insert("from_name".into(), or(col(r, "from_name"), col(r, "from_addr").clone()));
    it.insert("from_addr".into(), col(r, "from_addr").clone());
    for (name, value) in mm_kernel::addressees::listed(text(r, "recipients")) {
        it.insert(name.into(), value);
    }
    it.insert("subject".into(), or(col(r, "subject"), json!("(no subject)")));
    it
}

/// How long before `now` the message of row `r` came, as a list's row says it (`rel_time`), in the person's `zone`.
pub fn came(r: &Row, now: Moment, zone: &dyn Zone) -> String {
    rel_time(text(r, "date_iso"), now, zone)
}

/// When a snoozed message wakes, as Snoozed says it in place of when it came.
pub fn wakes(r: &Row, now: Moment, zone: &dyn Zone) -> String {
    let wakes = int(r, "snoozed_until").map(|ts| rel_time_future(ts, now, zone)).unwrap_or_default();
    format!("wakes {wakes}")
}

/// What a thread waits on, as Waiting says it in place of when it came: a reply to what you sent (whom it went to is
/// the first address), or yours.
pub fn waiting_label(r: &Row, now: Moment, zone: &dyn Zone) -> String {
    if text(r, "f_kind") == Some("sent") {
        format!("Sent {} ago · no reply", ago(int(r, "f_first_sent"), now))
    } else {
        format!("Awaiting your reply · {}", rel_time(text(r, "date_iso"), now, zone))
    }
}

/// What Reply later says of a thread in place of when it came.
pub const REPLY_LATER_LABEL: &str = "Reply later";

/// The message a reply to `account`'s conversation answers, by its key: the latest that is neither a draft nor from an
/// address in `own`, every account's (lowercase), so a reply already saved or sent there is never the one answered. In a
/// conversation between two of them, the latest that isn't from `account`; with neither, the latest that is no draft, and
/// else the latest.
pub fn answered_next(rows: &[Row], account: &str, own: &[String]) -> Value {
    let said = || rows.iter().rev().filter(|r| !truthy(col(r, "draft")));
    let from = |r: &Row| text(r, "from_addr").unwrap_or_default().trim().to_lowercase();
    let account = account.to_lowercase();
    said()
        .find(|r| !own.contains(&from(r)))
        .or_else(|| said().find(|r| from(r) != account))
        .or_else(|| said().next())
        .or(rows.last())
        .map_or(Value::Null, |r| col(r, "message_key").clone())
}

/// A conversation's messages as it opens, each once: a Gmail copy in the Inbox and in All Mail is one message. One
/// with no Message-ID has nothing to be the same as.
pub fn thread_items(rows: &[Row], now: Moment, zone: &dyn Zone) -> Vec<Value> {
    let mut seen_ids = std::collections::HashSet::new();
    let mut items = Vec::new();
    for r in rows {
        let id = text(r, "message_id").map(mm_kernel::text::strip).unwrap_or_default();
        let id = if id.is_empty() { format!("pk:{}", col(r, "pk")) } else { id.to_owned() };
        if !seen_ids.insert(id) {
            continue;
        }
        let mut it = who(r);
        it.insert("when".into(), Value::String(came(r, now, zone)));
        it.insert("snippet".into(), cut(r, "snippet", SNIPPET_CHARS));
        for name in ["seen", "flagged", "answered", "draft", "has_attach", "is_junk"] {
            it.insert(name.into(), flag(r, name));
        }
        items.push(Value::Object(it));
    }
    items
}
