//! What the contexts' adapters share: the documents a context keeps whole and the undo stack. A write block is
//! `Database::write`.

use mm_kernel::seams::Moment;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::mailbox_commands::Block;

/// A document's text, None when there is none yet.
pub fn document_text(c: &Connection, name: &str) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT body FROM documents WHERE name=?", [name], |r| r.get(0)).optional()
}

/// What a document holds as JSON parses it: null when there is none yet, or its text won't parse.
pub fn document(c: &Connection, name: &str) -> rusqlite::Result<Value> {
    Ok(document_text(c, name)?.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null))
}

/// `value` as the whole document, a version on from the last, written indented by two spaces, nothing past ASCII
/// escaped.
pub fn write_document(c: &Connection, name: &str, value: &Value, now_iso: &str) -> rusqlite::Result<()> {
    let body = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_owned());
    c.execute(
        "INSERT INTO documents(name, body, changed_at) VALUES(?, ?, ?) ON CONFLICT(name) DO UPDATE SET \
         body=excluded.body, version=documents.version+1, changed_at=excluded.changed_at",
        rusqlite::params![name, body, now_iso],
    )?;
    Ok(())
}

/// Put `entry` on the undo stack in this block, as the Mailbox puts one there (`mm_mailbox::undo::push`): on top, or
/// among the children of `group` when the top gathers it; then only the newest kept, none older than a day.
pub fn push_undo(c: &Connection, entry: &Value, group: Option<&str>, now: Moment) -> rusqlite::Result<()> {
    mm_mailbox::undo::push(&Block(c), entry, group, now).map_err(|_| rusqlite::Error::InvalidQuery)
}

/// Put `entries` on the undo stack as `group`'s children in this block (`mm_mailbox::undo::push_many`).
pub fn push_undo_many(c: &Connection, entries: &[Value], group: &str, now: Moment) -> rusqlite::Result<()> {
    mm_mailbox::undo::push_many(&Block(c), entries, group, now).map_err(|_| rusqlite::Error::InvalidQuery)
}

/// The undo stack, oldest first, none older than a day.
pub fn undo_entries(c: &Connection, oldest_kept_iso: &str) -> rusqlite::Result<Vec<Value>> {
    c.prepare_cached("SELECT entry FROM undo_entries WHERE created_at >= ? ORDER BY id")?
        .query_map([oldest_kept_iso], |r| r.get::<_, String>(0))?
        .map(|text| text.map(|t| serde_json::from_str(&t).unwrap_or(Value::Null)))
        .collect()
}
