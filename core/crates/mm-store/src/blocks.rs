//! What the contexts' adapters share: the documents a context keeps whole, the undo stack and a mark for the mail
//! server. A write block is `Database::write`.

use mm_kernel::seams::Moment;
use mm_mailbox::command_ports::Tx;
use mm_mailbox::marks::{self, By};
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

/// Put `entries` on the undo stack under `group` in this block, as the Mailbox puts them there
/// (`mm_mailbox::undo::push`).
pub fn push_undo(c: &Connection, entries: &[Value], group: &str, now: Moment) -> rusqlite::Result<()> {
    mm_mailbox::undo::push(&Block(c), entries, group, now).map_err(|_| rusqlite::Error::InvalidQuery)
}

/// Queue `flags` for the server of the message at `pk`, shown on it at once, as the Mailbox queues a person's
/// (`mm_mailbox::marks::queue`), though nobody asked for these. False where that request was seen before, or there is
/// no such message.
pub fn queue_flags(c: &Connection, pk: i64, flags: &[(&str, bool)], request: &str, at: &str) -> rusqlite::Result<bool> {
    let block = Block(c);
    let queued = match block.message(pk) {
        Ok(Some(row)) => marks::queue(&block, &row, flags, By::Itself, request, at),
        Ok(None) => Ok(None),
        Err(fault) => Err(fault),
    };
    queued.map(|id| id.is_some()).map_err(|_| rusqlite::Error::InvalidQuery)
}

/// The undo stack, oldest first, none older than a day.
pub fn undo_entries(c: &Connection, oldest_kept_iso: &str) -> rusqlite::Result<Vec<Value>> {
    c.prepare_cached("SELECT entry FROM undo_entries WHERE created_at >= ? ORDER BY id")?
        .query_map([oldest_kept_iso], |r| r.get::<_, String>(0))?
        .map(|text| text.map(|t| serde_json::from_str(&t).unwrap_or(Value::Null)))
        .collect()
}
