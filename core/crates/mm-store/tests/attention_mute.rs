//! A mute and the undo entry that takes it back, as the store writes them: in one block, so both land or neither
//! does. Were they two, a write that failed between them, or a process stopped there, would leave a thread muted and
//! its mail marked read, here and on its server, with nothing on the stack to take that back.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_attention::muting::undo_entry;
use mm_attention::ports::{AttentionBook, MuteFound, MuteUndo};
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::attention::AttentionStore;
use mm_store::migrate::Ready;
use mm_store::{Database, DbKey};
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

/// 2026-11-02 12:00:00 UTC.
const NOW: i64 = 1_793_620_800;
const WHEN: &str = "2026-11-02T12:00:00+00:00";
const ADA: &str = "ada@example.test";

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(NOW * 1_000_000)
    }
}

/// A new database holding two of Ada's messages in her Inbox, in one thread: the first read, the second not.
fn database(dir: &Path) -> Arc<Database> {
    let database = Database::new(dir.join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
    assert_eq!(database.ready(&Frozen), Ok(Ready::Made));
    database
        .write(|c| {
            for (key, seen) in [(1, 1), (2, 0)] {
                c.execute(
                    "INSERT INTO message_identity (key, account, identity) VALUES (?, ?, ?)",
                    rusqlite::params![key, ADA, format!("<m{key}@example.test>")],
                )?;
                c.execute(
                    "INSERT INTO messages (pk, account, kind, folder, uid, message_key, message_id, thread_id, seen) \
                     VALUES (?, ?, 'imap', 'INBOX', ?, ?, ?, 't1', ?)",
                    rusqlite::params![key, ADA, key, key, format!("<m{key}@example.test>"), seen],
                )?;
            }
            Ok(())
        })
        .unwrap();
    Arc::new(database)
}

fn muted(database: &Database) -> Vec<String> {
    database.read(|c| c.prepare("SELECT thread_id FROM muted")?.query_map([], |r| r.get(0))?.collect()).unwrap()
}

fn unread(database: &Database) -> Vec<i64> {
    database
        .read(|c| c.prepare("SELECT pk FROM messages WHERE seen=0 ORDER BY pk")?.query_map([], |r| r.get(0))?.collect())
        .unwrap()
}

fn queued(database: &Database) -> i64 {
    database.read(|c| c.query_row("SELECT COUNT(*) FROM mail_commands", [], |r| r.get(0))).unwrap()
}

fn stack(database: &Database) -> Vec<Value> {
    let entries: Vec<String> = database
        .read(|c| c.prepare("SELECT entry FROM undo_entries ORDER BY id")?.query_map([], |r| r.get(0))?.collect())
        .unwrap();
    entries.iter().map(|entry| serde_json::from_str(entry).unwrap()).collect()
}

fn entry(found: &MuteFound) -> Value {
    undo_entry(ADA, "t1", &found.unread, found.member.as_ref())
}

fn undo(group: Option<&str>) -> MuteUndo<'_> {
    MuteUndo { entry: &entry, group, now: Moment::from_micros(NOW * 1_000_000) }
}

#[test]
fn a_mute_and_its_undo_entry_land_together() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let found = book.mute(ADA, "t1", WHEN, &undo(None)).unwrap().unwrap();
    assert_eq!(found.unread.len(), 1);
    assert_eq!(muted(&database), ["t1"]);
    assert_eq!(unread(&database), Vec::<i64>::new());
    assert_eq!(queued(&database), 1, "the read mark goes to the server");
    let entry = json!({"kind": "mute", "account": ADA, "thread_id": "t1", "unread": [[2, "INBOX"]],
                       "label": "Muted", "member": [1, "INBOX"]});
    assert_eq!(stack(&database), [entry]);
}

#[test]
fn a_mute_whose_undo_entry_cant_be_written_changes_nothing() {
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
    assert!(book.mute(ADA, "t1", WHEN, &undo(None)).is_err());
    assert_eq!(muted(&database), Vec::<String>::new(), "the mute went back with the entry that didn't land");
    assert_eq!(unread(&database), [2], "and so did its read mark");
    assert_eq!(queued(&database), 0, "and what it asked of the server");
    assert_eq!(stack(&database), Vec::<Value>::new());
}

#[test]
fn a_thread_muted_already_puts_nothing_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.mute(ADA, "t1", WHEN, &undo(None)).unwrap().unwrap();
    assert_eq!(book.mute(ADA, "t1", WHEN, &undo(None)).unwrap(), None);
    assert_eq!(stack(&database).len(), 1);
}

#[test]
fn a_mute_in_a_group_joins_the_groups_entry_in_the_same_block() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.mute(ADA, "t1", WHEN, &undo(Some("g1"))).unwrap().unwrap();
    let held = stack(&database);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!((&held[0]["kind"], &held[0]["group"]), (&json!("bulk"), &json!("g1")));
    assert_eq!(held[0]["children"][0]["kind"], json!("mute"));
}
