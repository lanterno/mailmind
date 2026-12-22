//! A snooze and the undo entry that takes it back, as the store writes them: in one block, so both land or neither
//! does. Were they two, a write that failed between them, or a process stopped there, would leave mail hidden with
//! nothing on the stack to bring it back, and the next Undo would take back whatever a person did before it.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_attention::ports::{AttentionBook, Message, Named, SnoozeUndo};
use mm_attention::snoozing::{restorations, undo_entry};
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_kernel::{MailConversation, MessageCopy, RowName};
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

const ADA: &str = "ada@example.test";
/// 2026-11-02 12:00:00 UTC, and a day on.
const NOW: i64 = 1_793_620_800;
const UNTIL: i64 = NOW + 86_400;

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(NOW * 1_000_000)
    }
}

/// A new database holding two of Ada's messages in her Inbox, in one thread.
fn database(dir: &Path) -> Arc<Database> {
    let database = Database::new(dir.join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
    assert_eq!(database.ready(&Frozen), Ok(Ready::Made));
    database
        .write(|c| {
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

/// The undo stack's entries, each a group's: its name, and what it holds.
fn stack(database: &Database) -> Vec<(String, Vec<Value>)> {
    let entries: Vec<String> = database
        .read(|c| {
            c.prepare("SELECT entry FROM undo_entries ORDER BY id")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap();
    let held = |entry: &String| {
        let entry: Value = serde_json::from_str(entry).unwrap();
        (entry["group"].as_str().unwrap().to_owned(), entry["children"].as_array().unwrap().clone())
    };
    entries.iter().map(held).collect()
}

fn undo(group: &str) -> SnoozeUndo<'_> {
    SnoozeUndo { entry: &undo_entry, group, now: Moment::from_micros(NOW * 1_000_000) }
}

/// The row of the message at `key`, which is its uid too, standing for itself.
fn row(key: i64) -> RowName {
    MessageCopy::new(key, "INBOX", key).into()
}

/// The same row standing for the conversation `thread_id`.
fn whole(key: i64, thread_id: &str) -> RowName {
    RowName { conversation: Some(MailConversation { account: ADA.into(), thread_id: thread_id.into() }), ..row(key) }
}

fn keys(named: &Named) -> Vec<Option<i64>> {
    named.messages.iter().map(|m: &Message| m.key).collect()
}

#[test]
fn a_snooze_and_its_undo_entry_land_together() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let hidden = book.snooze(&[whole(1, "t1")], UNTIL, &undo("g1")).unwrap();
    assert_eq!((keys(&hidden), hidden.rows_failed), (vec![Some(1), Some(2)], 0));
    assert_eq!(snoozed(&database), [(1, UNTIL), (2, UNTIL)]);
    let entry = json!({"kind": "snooze", "pks": [1, 2], "where": [[1, "INBOX"], [2, "INBOX"]],
                       "prev_until": [null, null], "label": "Snoozed"});
    assert_eq!(stack(&database), [("g1".to_owned(), vec![entry])]);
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
    assert!(book.snooze(&[row(1), row(2)], UNTIL, &undo("g1")).is_err());
    assert_eq!(snoozed(&database), [], "the snooze went back with the entry that didn't land");
    assert_eq!(stack(&database), []);
}

#[test]
fn a_snooze_that_names_nothing_puts_nothing_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let gone = [row(9), whole(9, "no-such-thread")];
    let none = Named { messages: Vec::new(), rows_failed: 2 };
    assert_eq!(book.snooze(&gone, UNTIL, &undo("g1")), Ok(none.clone()));
    assert_eq!(book.unsnooze(&gone), Ok(none));
    assert_eq!(stack(&database), []);
}

#[test]
fn a_row_names_its_copy_or_the_whole_of_the_conversation_its_message_is_in_now() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let snoozing = |rows: &[RowName]| {
        let named = book.snooze(rows, UNTIL, &undo("g1")).unwrap();
        book.unsnooze(rows).unwrap();
        (keys(&named), named.rows_failed)
    };
    assert_eq!(snoozing(&[row(2)]), (vec![Some(2)], 0), "one message alone, whatever it is in");
    assert_eq!(snoozing(&[row(1), whole(2, "t1"), row(1)]), (vec![Some(1), Some(2)], 0), "each once");
    assert_eq!(snoozing(&[whole(1, "t0")]), (vec![Some(1), Some(2)], 0), "arriving mail joined t0 to t1");
    assert_eq!(snoozing(&[whole(9, "t1")]), (vec![Some(1), Some(2)], 0), "its message has gone, and t1 hasn't");
    assert_eq!(snoozing(&[row(9), row(2)]), (vec![Some(2)], 1), "a row that has gone is left out");
}

#[test]
fn two_copies_in_one_folder_share_a_snooze_and_an_undo_brings_both_back() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    database
        .write(|c| {
            c.execute_batch(
                "INSERT INTO messages (pk, account, kind, folder, uid, message_key, thread_id, seen) \
                 SELECT 3, account, kind, folder, 3, message_key, thread_id, seen FROM messages WHERE pk=1",
            )
        })
        .unwrap();
    let book = AttentionStore::new(database.clone());
    book.snooze(&[whole(1, "t1")], UNTIL, &undo("g1")).unwrap();
    book.restore_snoozes(&restorations(&stack(&database)[0].1[0])).unwrap();
    assert_eq!(snoozed(&database), []);
}

#[test]
fn a_snooze_in_a_group_joins_the_groups_entry_in_the_same_block() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.snooze(&[row(1)], UNTIL, &undo("g1")).unwrap();
    book.snooze(&[row(2)], UNTIL, &undo("g1")).unwrap();
    let held: Vec<(String, usize)> = stack(&database).into_iter().map(|(group, held)| (group, held.len())).collect();
    assert_eq!(held, [("g1".to_owned(), 2)]);
    assert_eq!(snoozed(&database), [(1, UNTIL), (2, UNTIL)]);
}
