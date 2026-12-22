//! A mute and the undo entry that takes it back, as the store writes them: in one block, so both land or neither
//! does. Were they two, a write that failed between them, or a process stopped there, would leave a thread muted and
//! its mail marked read, here and on its server, with nothing on the stack to take that back.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_attention::muting::undo_entry;
use mm_attention::ports::{AttentionBook, MuteUndo};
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

/// A new database holding three of Ada's messages in her Inbox: two in one thread, the first read and the second not,
/// and one in a thread of its own, not read.
fn database(dir: &Path) -> Arc<Database> {
    let database = Database::new(dir.join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
    assert_eq!(database.ready(&Frozen), Ok(Ready::Made));
    database
        .write(|c| {
            for (key, thread_id, seen) in [(1, "t1", 1), (2, "t1", 0), (3, "t2", 0)] {
                c.execute(
                    "INSERT INTO message_identity (key, account, identity) VALUES (?, ?, ?)",
                    rusqlite::params![key, ADA, format!("<m{key}@example.test>")],
                )?;
                c.execute(
                    "INSERT INTO messages (pk, account, kind, folder, uid, message_key, message_id, thread_id, seen) \
                     VALUES (?, ?, 'imap', 'INBOX', ?, ?, ?, ?, ?)",
                    rusqlite::params![key, ADA, key, key, format!("<m{key}@example.test>"), thread_id, seen],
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

/// The undo stack's entries, each a group's: its name, and what it holds.
fn stack(database: &Database) -> Vec<(String, Vec<Value>)> {
    let entries: Vec<String> = database
        .read(|c| c.prepare("SELECT entry FROM undo_entries ORDER BY id")?.query_map([], |r| r.get(0))?.collect())
        .unwrap();
    let held = |entry: &String| {
        let entry: Value = serde_json::from_str(entry).unwrap();
        (entry["group"].as_str().unwrap().to_owned(), entry["children"].as_array().unwrap().clone())
    };
    entries.iter().map(held).collect()
}

fn undo(group: &str) -> MuteUndo<'_> {
    MuteUndo { entry: &undo_entry, group, now: Moment::from_micros(NOW * 1_000_000) }
}

fn thread(thread_id: &str) -> MailConversation {
    MailConversation { account: ADA.into(), thread_id: thread_id.into() }
}

#[test]
fn a_mute_and_its_undo_entry_land_together() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let found = book.mute(&[thread("t1")], WHEN, &undo("g1")).unwrap();
    assert_eq!(found.iter().map(|it| it.unread.len()).collect::<Vec<_>>(), [1]);
    assert_eq!(muted(&database), ["t1"]);
    assert_eq!(unread(&database), [3], "the other thread's mail is left as it is");
    assert_eq!(queued(&database), 1, "the read mark goes to the server");
    let entry = json!({"kind": "mute", "account": ADA, "thread_id": "t1", "unread": [[2, "INBOX"]],
                       "label": "Muted", "member": [1, "INBOX"]});
    assert_eq!(stack(&database), [("g1".to_owned(), vec![entry])]);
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
    assert!(book.mute(&[thread("t1"), thread("t2")], WHEN, &undo("g1")).is_err());
    assert_eq!(muted(&database), Vec::<String>::new(), "the mutes went back with the entry that didn't land");
    assert_eq!(unread(&database), [2, 3], "and so did their read marks");
    assert_eq!(queued(&database), 0, "and what it asked of the server");
    assert_eq!(stack(&database), []);
}

#[test]
fn a_thread_muted_already_puts_nothing_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.mute(&[thread("t1")], WHEN, &undo("g1")).unwrap();
    assert_eq!(book.mute(&[thread("t1")], WHEN, &undo("g1")).unwrap(), []);
    assert_eq!(stack(&database).len(), 1);
    let both = book.mute(&[thread("t1"), thread("t2")], WHEN, &undo("g2")).unwrap();
    assert_eq!(both.iter().map(|it| it.conversation.clone()).collect::<Vec<_>>(), [thread("t2")]);
    let (group, held) = stack(&database).swap_remove(1);
    assert_eq!((group.as_str(), held.len()), ("g2", 1));
    assert_eq!(held[0]["thread_id"], json!("t2"), "only the one it muted goes back");
}

#[test]
fn conversations_muted_at_once_are_one_thing_to_take_back() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    book.mute(&[thread("t1"), thread("t2")], WHEN, &undo("g1")).unwrap();
    assert_eq!(muted(&database), ["t1", "t2"]);
    let held = stack(&database);
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].1.iter().map(|entry| &entry["thread_id"]).collect::<Vec<_>>(), ["t1", "t2"]);
    book.unmute(&[thread("t1"), thread("t2")]).unwrap();
    assert_eq!(muted(&database), Vec::<String>::new());
}

#[test]
fn a_row_is_in_the_conversation_its_message_is_in_now_or_the_one_it_names_while_any_of_that_is_here() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let book = AttentionStore::new(database.clone());
    let row = |key: i64, folder: &str| RowName::from(MessageCopy::new(key, folder, key));
    let whole = |key: i64, thread_id: &str| RowName { conversation: Some(thread(thread_id)), ..row(key, "INBOX") };
    let found = book
        .conversations(&[row(2, "INBOX"), row(3, "Archive"), whole(1, "t0"), whole(9, "t2"), row(9, "INBOX")])
        .unwrap();
    assert_eq!(found, [Some(thread("t1")), Some(thread("t2")), Some(thread("t1")), Some(thread("t2")), None]);
    let elsewhere = MailConversation { account: "bea@example.test".into(), thread_id: "t2".into() };
    let gone = [whole(9, "t9"), whole(9, ""), RowName { conversation: Some(elsewhere), ..row(9, "INBOX") }];
    assert_eq!(book.conversations(&gone).unwrap(), [None, None, None], "no conversation of that name is here");
}
