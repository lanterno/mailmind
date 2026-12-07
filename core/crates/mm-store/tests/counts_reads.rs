//! What the Rust server's counts read through the store: an account's labels, its stored inbox, the rule book and
//! each folder's sync health.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_curation::cleanup_ports::ScannedInbox;
use mm_curation::ports::{RuleBook, Stored, StoredInbox};
use mm_curation::rulebook::Rules;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::ports::{StoredLabels, StoredSyncs};
use mm_store::curation::CurationStore;
use mm_store::{Database, DbKey, Store};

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

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

const ROWS: &str = r"
CREATE TABLE message_labels (message_pk INTEGER NOT NULL, label TEXT NOT NULL, PRIMARY KEY(message_pk, label));
CREATE TABLE documents (name TEXT PRIMARY KEY, body TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, changed_at TEXT);
CREATE TABLE sync_state (account TEXT, folder TEXT, last_ok_ts TEXT, last_error TEXT, last_error_ts TEXT,
  last_error_kind TEXT, sync_count INTEGER, PRIMARY KEY(account, folder));
INSERT INTO messages (pk, account, kind, folder, uid, from_addr, subject, bucket, list_unsub_raw, deleted, message_key,
  pending_removal) VALUES
  (1, 'ada@example.test', 'gmail', 'INBOX', 1, 'lin@example.test', 'Lunch', 'other/personal-ish', NULL, 0, 1, NULL),
  (2, 'ada@example.test', 'gmail', '[Gmail]/All Mail', 1, 'lin@example.test', 'Lunch', NULL, NULL, 0, 1, NULL),
  (3, 'ada@example.test', 'gmail', 'INBOX', 2, 'news@loom.example.test', NULL, NULL, '<https://loom.example.test/u>', 0,
   2, NULL),
  (4, 'ada@example.test', 'gmail', 'INBOX', 3, 'gone@example.test', 'Old', NULL, NULL, 1, 3, NULL),
  (5, 'ada@example.test', 'gmail', 'INBOX', 4, 'leaving@example.test', 'Moved', NULL, NULL, 0, 4, 1),
  (6, 'bea@example.test', 'imap', 'INBOX', 1, 'ivo@example.test', 'Hi', NULL, NULL, 0, 9, NULL);
INSERT INTO message_labels VALUES (1, 'Receipts'), (2, 'Receipts'), (3, 'apple'), (1, '\Important'), (5, 'Zeta'),
  (6, 'Bea''s');
INSERT INTO sync_state VALUES ('bea@example.test', 'INBOX', '2026-11-01T10:00:00+00:00', NULL, NULL, NULL, 2),
  ('ada@example.test', 'INBOX', NULL, 'TimeoutError', '2026-11-01T11:00:00+00:00', 'TIMEOUT', NULL);
";

fn database() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailmind.db");
    let key = DbKey::from_bytes([0x5e; 32]);
    Store::open(&path, &key).unwrap().create_list_tables().unwrap();
    let database = Database::new(path, key, Arc::new(Open));
    database.read(|c| c.execute_batch(ROWS)).unwrap();
    (dir, database)
}

#[test]
fn an_account_s_labels_count_each_message_once_and_leave_out_gmail_s_own() {
    let (_dir, database) = database();
    assert_eq!(
        database.labels_of_account("ada@example.test").unwrap(),
        [("apple".to_owned(), 1), ("Receipts".to_owned(), 1)]
    );
    assert_eq!(database.labels_of_account("bea@example.test").unwrap(), [("Bea's".to_owned(), 1)]);
    assert!(database.labels_of_account("cy@example.test").unwrap().is_empty());
}

#[test]
fn a_stored_inbox_leaves_out_what_is_deleted_or_on_its_way_out() {
    let (_dir, database) = database();
    let inboxes = database.stored_inboxes(&["cy@example.test", "ada@example.test", "bea@example.test"]).unwrap();
    let senders: Vec<Vec<&str>> =
        inboxes.iter().map(|inbox| inbox.iter().map(|s| s.from_addr.as_deref().unwrap()).collect()).collect();
    assert_eq!(senders, [vec![], vec!["lin@example.test", "news@loom.example.test"], vec!["ivo@example.test"]]);
    assert_eq!(
        inboxes[1][1],
        Stored {
            from_addr: Some("news@loom.example.test".into()),
            list_unsub_raw: Some("<https://loom.example.test/u>".into()),
            ..Stored::default()
        }
    );
}

#[test]
fn a_stored_inbox_says_what_was_read_and_what_was_starred() {
    let (_dir, database) = database();
    database
        .read(|c| {
            c.execute_batch("UPDATE messages SET seen=1 WHERE pk IN (1, 3); UPDATE messages SET flagged=1 WHERE pk=3;")
        })
        .unwrap();
    let inboxes = database.stored_inboxes(&["ada@example.test"]).unwrap();
    let flags: Vec<(bool, bool)> = inboxes[0].iter().map(|s| (s.seen, s.flagged)).collect();
    assert_eq!(flags, [(true, false), (true, true)]);
}

#[test]
fn a_stored_inbox_is_a_sweeps_to_read_once_a_first_scan_has_read_it_whole() {
    let (_dir, database) = database();
    database
        .read(|c| {
            c.execute_batch(
                "ALTER TABLE sync_state ADD COLUMN scan_state TEXT NOT NULL DEFAULT 'never';
                 UPDATE messages SET message_id='<lunch@example.test>', seen=1 WHERE pk=1;",
            )
        })
        .unwrap();
    // A warm read only the newest, and a first scan still reading older mail, leave it to the server.
    for state in ["never", "recent", "down-to:2"] {
        database.read(|c| c.execute("UPDATE sync_state SET scan_state=?1 WHERE folder='INBOX'", [state])).unwrap();
        assert_eq!(database.scanned("ada@example.test").unwrap(), None, "{state}");
    }
    database.read(|c| c.execute_batch("UPDATE sync_state SET scan_state='synced' WHERE folder='INBOX'")).unwrap();
    assert_eq!(database.scanned("cy@example.test").unwrap(), None, "no scan of it at all");
    let mut copies = database.scanned("ada@example.test").unwrap().unwrap();
    copies.sort_by_key(|c| c.uid);
    let said: Vec<(i64, Option<&str>, Option<&str>, bool)> =
        copies.iter().map(|c| (c.uid, c.message_id.as_deref(), c.stored.from_addr.as_deref(), c.stored.seen)).collect();
    assert_eq!(
        said,
        [
            (1, Some("<lunch@example.test>"), Some("lin@example.test"), true),
            (2, None, Some("news@loom.example.test"), false)
        ],
        "what is deleted or on its way out is left out"
    );
    assert_eq!(copies[1].stored.list_unsub_raw.as_deref(), Some("<https://loom.example.test/u>"));
}

#[test]
fn the_rule_book_is_its_document_empty_before_a_rule_is_made_and_a_fault_when_it_wont_parse() {
    let (_dir, database) = database();
    let database = Arc::new(database);
    let book = CurationStore::new(database.clone(), Arc::new(Frozen));
    assert_eq!(book.load().unwrap(), Rules::default());
    database
        .read(|c| {
            c.execute(
                "INSERT INTO documents(name, body) VALUES('rules', '{\"keep_senders\": [\"A@example.test\"]}')",
                [],
            )
        })
        .unwrap();
    assert_eq!(book.load().unwrap().list("keep_senders"), ["a@example.test"]);
    database.read(|c| c.execute("UPDATE documents SET body='{' WHERE name='rules'", [])).unwrap();
    assert_eq!(book.load().unwrap_err(), Fault::new("MalformedRules"));
}

#[test]
fn each_folder_s_sync_health_comes_by_account_then_folder() {
    let (_dir, database) = database();
    let health = database.sync_health().unwrap();
    let named: Vec<(&str, i64, Option<&str>)> =
        health.iter().map(|h| (h.account.as_str(), h.sync_count, h.last_error_kind.as_deref())).collect();
    assert_eq!(named, [("ada@example.test", 0, Some("TIMEOUT")), ("bea@example.test", 2, None)]);
}
