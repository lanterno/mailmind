//! A snooze and the undo entry that takes it back, as the store writes them: in one block, so both land or neither
//! does. Were they two, a write that failed between them, or a process stopped there, would leave mail hidden with
//! nothing on the stack to bring it back, and the next Undo would take back whatever a person did before it.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_attention::ports::{AttentionBook, SnoozeUndo};
use mm_attention::snoozing::undo_entry;
use mm_kernel::seams::{Moment, Outside, Tripped};
use mm_store::attention::AttentionStore;
use mm_store::{Database, DbKey, Store};
use serde_json::{Value, json};

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// The tables a snooze touches beyond the list's, as the newest schema golden has them.
const TABLES: &str = "
CREATE TABLE snoozes( message_key INTEGER NOT NULL REFERENCES message_identity(key) ON DELETE CASCADE,
  folder TEXT NOT NULL, until INTEGER NOT NULL, PRIMARY KEY(message_key, folder));
CREATE TABLE undo_entries (id INTEGER PRIMARY KEY AUTOINCREMENT, grp TEXT, entry TEXT NOT NULL,
  created_at TEXT NOT NULL);
";

const ADA: &str = "ada@example.test";
/// 2026-11-02 12:00:00 UTC, and a day on.
const NOW: i64 = 1_793_620_800;
const UNTIL: i64 = NOW + 86_400;

/// A database holding two of Ada's messages in her Inbox, in one thread.
fn database(dir: &Path) -> Arc<Database> {
    let key = DbKey::from_bytes([0x5e; 32]);
    let path = dir.join("mailmind.db");
    Store::open(&path, &key).unwrap().create_list_tables().unwrap();
    let database = Database::new(path, key, Arc::new(Open));
    database
        .write(|c| {
            c.execute_batch(TABLES)?;
            for key in [1, 2] {
                c.execute(
                    "INSERT INTO message_identity (key, account, identity) VALUES (?, ?, ?)",
                    rusqlite::params![key, ADA, format!("<m{key}@example.test>")],
                )?;
                c.execute(
                    "INSERT INTO messages (pk, account, kind, folder, uid, message_key, thread_id, seen) \
                     VALUES (?, ?, 'imap', 'INBOX', ?, ?, 't1', 1)",
                    rusqlite::params![key, ADA, key, key],
                )?;
            }
            Ok(())
        })
        .unwrap();
    Arc::new(database)
}

fn snoozed(database: &Database) -> Vec<(i64, i64)> {
    database
        .read(|c| {
            c.prepare("SELECT message_key, until FROM snoozes ORDER BY 1")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap()
}

fn stack(database: &Database) -> Vec<Value> {
    let entries: Vec<String> = database
        .read(|c| {
            c.prepare("SELECT entry FROM undo_entries ORDER BY id")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap();
    entries.iter().map(|entry| serde_json::from_str(entry).unwrap()).collect()
}

fn undo(group: Option<&str>) -> SnoozeUndo<'_> {
    SnoozeUndo { entry: &undo_entry, group, now: Moment::from_micros(NOW * 1_000_000) }
}

#[test]
fn a_snooze_and_its_undo_entry_land_together() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let hidden = book.snooze(Some((ADA, "t1")), &[], UNTIL, &undo(None)).unwrap();
    assert_eq!(hidden.iter().map(|(pk, _)| *pk).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(snoozed(&database), [(1, UNTIL), (2, UNTIL)]);
    let entry = json!({"kind": "snooze", "pks": [1, 2], "where": [[1, "INBOX"], [2, "INBOX"]],
                       "prev_until": [null, null], "label": "Snoozed"});
    assert_eq!(stack(&database), [entry]);
}

#[test]
fn a_snooze_whose_undo_entry_cant_be_written_hides_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    // The stack refuses a new entry, as a write that fails part way through the block would.
    database
        .write(|c| {
            c.execute_batch(
                "CREATE TRIGGER stack_refuses BEFORE INSERT ON undo_entries \
                 BEGIN SELECT RAISE(ABORT, 'the stack is closed'); END;",
            )
        })
        .unwrap();
    let book = AttentionStore::new(database.clone());
    assert!(book.snooze(None, &[1, 2], UNTIL, &undo(None)).is_err());
    assert_eq!(snoozed(&database), [], "the snooze went back with the entry that didn't land");
    assert_eq!(stack(&database), Vec::<Value>::new());
}

#[test]
fn a_snooze_that_names_nothing_puts_nothing_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    assert_eq!(book.snooze(Some((ADA, "no-such-thread")), &[], UNTIL, &undo(Some("g1"))).unwrap(), []);
    assert_eq!(stack(&database), Vec::<Value>::new());
}

#[test]
fn a_snooze_in_a_group_joins_the_groups_entry_in_the_same_block() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.snooze(None, &[1], UNTIL, &undo(Some("g1"))).unwrap();
    book.snooze(None, &[2], UNTIL, &undo(Some("g1"))).unwrap();
    let held = stack(&database);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!((&held[0]["kind"], &held[0]["group"]), (&json!("bulk"), &json!("g1")));
    assert_eq!(held[0]["children"].as_array().unwrap().len(), 2);
    assert_eq!(snoozed(&database), [(1, UNTIL), (2, UNTIL)]);
}
