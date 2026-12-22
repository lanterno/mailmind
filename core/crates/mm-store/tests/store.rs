//! The encrypted store: keyed before anything reads it, and the list's two queries.

#![allow(clippy::unwrap_used)]

use mm_kernel::Refusal;
use mm_store::{DbKey, NewMessage, Store};

fn key() -> DbKey {
    DbKey::from_bytes([0x42; 32])
}

fn message(account: &str, folder: &str, uid: i64, ts: i64) -> NewMessage {
    NewMessage {
        account: account.into(),
        folder: folder.into(),
        uid,
        message_id: format!("<{uid}.{folder}@{account}>"),
        from_name: "Ada Example".into(),
        from_addr: "ada@example.test".into(),
        subject: format!("Subject {uid}"),
        snippet: "Fictional text.".into(),
        ts,
        seen: uid % 2 == 0,
        flagged: false,
        has_attach: false,
    }
}

fn store() -> Store {
    let mut store = Store::open_in_memory(&key()).unwrap();
    store.create_list_tables().unwrap();
    store
        .add_messages([
            message("a@example.test", "INBOX", 1, 100),
            message("a@example.test", "INBOX", 2, 300),
            message("b@example.test", "INBOX", 1, 200),
            message("a@example.test", "Archive", 3, 400),
            message("c@example.test", "INBOX", 1, 500),
        ])
        .unwrap();
    store
}

#[test]
fn the_file_on_disk_is_unreadable_without_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    {
        let mut store = Store::open(&path, &key()).unwrap();
        store.create_list_tables().unwrap();
        store.add_messages([message("a@example.test", "INBOX", 1, 100)]).unwrap();
    }
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"));
    assert!(!bytes.windows(16).any(|w| w == b"ada@example.test"));
    assert_eq!(Store::open(&path, &DbKey::from_bytes([0x43; 32])).err(), Some(Refusal::KeyDoesNotFit));
    assert!(Store::open(&path, &key()).is_ok());
}

#[test]
fn a_file_another_connection_has_locked_is_not_a_wrong_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    // Keyed through the store first, which waits until SQLCipher is active in the process: the holder's own key,
    // given straight to SQLCipher, would be refused while another test's first open is still activating it (#70).
    drop(Store::open_in_memory(&key()).unwrap());
    let holder = rusqlite::Connection::open(&path).unwrap();
    holder.execute_batch(&format!("PRAGMA key = \"x'{}'\";", "42".repeat(32))).unwrap();
    holder.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE t(x); BEGIN EXCLUSIVE;").unwrap();
    let refusal = Store::open(&path, &key()).err().unwrap();
    assert!(matches!(refusal, Refusal::Storage { .. }), "{refusal:?}");
    holder.execute_batch("COMMIT").unwrap();
    assert!(Store::open(&path, &key()).is_ok());
}

#[test]
fn a_file_that_is_not_a_database_is_refused_as_the_key() {
    // SQLCipher cannot tell the two apart, and says so the same way.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    std::fs::write(&path, [0x5a; 8192]).unwrap();
    assert_eq!(Store::open(&path, &key()).err(), Some(Refusal::KeyDoesNotFit));
}

#[test]
fn it_runs_sqlcipher() {
    assert!(store().cipher_version().unwrap().starts_with('4'));
}

#[test]
fn a_folder_is_listed_newest_first_of_every_account_or_of_one_without_other_folders() {
    let store = store();
    let listed = |account: Option<&str>| -> Vec<(String, i64)> {
        let rows = store.rows(&store.list_order(account, "INBOX").unwrap()).unwrap();
        rows.into_iter()
            .map(|row| {
                let row = row.unwrap();
                (row["account"].as_str().unwrap().to_owned(), row["ts"].as_i64().unwrap())
            })
            .collect()
    };
    let said =
        |rows: &[(&str, i64)]| -> Vec<(String, i64)> { rows.iter().map(|(a, t)| ((*a).to_owned(), *t)).collect() };
    let every = [("c@example.test", 500), ("a@example.test", 300), ("b@example.test", 200), ("a@example.test", 100)];
    assert_eq!(listed(None), said(&every));
    assert_eq!(listed(Some("a@example.test")), said(&[("a@example.test", 300), ("a@example.test", 100)]));
    assert!(listed(Some("nobody@example.test")).is_empty());
}

#[test]
fn a_message_being_removed_is_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let mut store = Store::open(&path, &key()).unwrap();
    store.create_list_tables().unwrap();
    store
        .add_messages([message("a@example.test", "INBOX", 1, 100), message("a@example.test", "INBOX", 2, 200)])
        .unwrap();
    assert_eq!(store.list_order(None, "INBOX").unwrap().len(), 2);
    // Another connection marks one, as an undoable move does.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch(&format!("PRAGMA key = \"x'{}'\";", "42".repeat(32))).unwrap();
    other.execute("UPDATE messages SET pending_removal = 1 WHERE uid = 2", []).unwrap();
    assert_eq!(store.list_order(None, "INBOX").unwrap().len(), 1);
}

#[test]
fn rows_come_in_the_order_asked_and_a_gone_row_is_none() {
    let store = store();
    let order = store.list_order(Some("a@example.test"), "INBOX").unwrap();
    let mut asked = order.clone();
    asked.reverse();
    asked.push(9_999);
    let rows = store.rows(&asked).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].as_ref().unwrap()["ts"], 100);
    assert!(rows[2].is_none());
}

#[test]
fn every_row_carries_its_durable_key() {
    let store = store();
    let order = store.list_order(None, "INBOX").unwrap();
    let keys: Vec<_> =
        store.rows(&order).unwrap().into_iter().map(|r| r.unwrap()["message_key"].as_i64().unwrap()).collect();
    let mut unique = keys.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), keys.len());
}

/// A store on disk with two of Ada's messages, and another connection to it, as the app's own writers are.
fn on_disk(dir: &tempfile::TempDir) -> (Store, rusqlite::Connection) {
    let path = dir.path().join("mail.db");
    let mut store = Store::open(&path, &key()).unwrap();
    store.create_list_tables().unwrap();
    store
        .add_messages([message("a@example.test", "INBOX", 1, 100), message("a@example.test", "INBOX", 2, 200)])
        .unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch(&format!("PRAGMA key = \"x'{}'\";", "42".repeat(32))).unwrap();
    (store, other)
}

#[test]
fn a_row_carries_the_copy_it_is_and_the_verdict_on_it_as_a_folders_list_reads_them() {
    let dir = tempfile::tempdir().unwrap();
    let (store, other) = on_disk(&dir);
    other
        .execute_batch(
            "UPDATE messages SET recipients = 'Lin <lin@example.test>', thread_id = 't2', bucket = 'PERSONAL', \
               date_iso = '2026-11-01T00:00:00+00:00' WHERE uid = 2;
             INSERT INTO assessments(message_key, summary, importance, category, action) \
               SELECT message_key, 'Asks about Monday', 4, 'action-needed', 'Reply' FROM messages WHERE uid = 2;",
        )
        .unwrap();
    let order = store.list_order(Some("a@example.test"), "INBOX").unwrap();
    let rows = store.rows(&order).unwrap();
    let (newest, oldest) = (rows[0].as_ref().unwrap(), rows[1].as_ref().unwrap());
    for (column, value) in [
        ("account", "a@example.test"),
        ("folder", "INBOX"),
        ("recipients", "Lin <lin@example.test>"),
        ("thread_id", "t2"),
        ("bucket", "PERSONAL"),
        ("date_iso", "2026-11-01T00:00:00+00:00"),
        ("summary", "Asks about Monday"),
        ("category", "action-needed"),
        ("action", "Reply"),
    ] {
        assert_eq!(newest[column], value, "{column}");
    }
    assert_eq!((newest["uid"].as_i64(), newest["importance"].as_i64()), (Some(2), Some(4)));
    assert!(oldest["summary"].is_null() && oldest["importance"].is_null(), "no verdict on it");
}

#[test]
fn a_fixture_made_before_its_tables_held_verdicts_reads_as_having_none() {
    let dir = tempfile::tempdir().unwrap();
    let (store, other) = on_disk(&dir);
    other.execute_batch("DROP TABLE assessments").unwrap();
    let order = store.list_order(Some("a@example.test"), "INBOX").unwrap();
    let rows = store.rows(&order).unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows.iter().map(|r| r.as_ref().unwrap()) {
        assert!(row["subject"].is_string());
        assert!(["importance", "summary", "action", "category"].iter().all(|c| row[*c].is_null()));
    }
}

#[test]
fn a_key_is_64_hex_digits_and_never_prints() {
    assert!(DbKey::from_hex(&"0f".repeat(32)).is_ok());
    assert!(DbKey::from_hex(&"0f".repeat(31)).is_err());
    assert!(DbKey::from_hex(&"zz".repeat(32)).is_err());
    let key = DbKey::from_hex(&"ab".repeat(32)).unwrap();
    assert_eq!(format!("{key:?}"), "DbKey(..)");
}

#[test]
fn a_list_is_read_in_its_order_and_never_sorted() {
    let store = store();
    for (account, index) in [(None, "idx_msg_listed"), (Some("a@example.test"), "idx_msg_acct_folder")] {
        let plan = store.list_order_plan(account, "INBOX").unwrap();
        assert!(plan[0].contains(&format!("INDEX {index}")), "{account:?}: {plan:?}");
        assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")), "{account:?}: {plan:?}");
    }
}

#[test]
fn the_list_tables_index_them_as_the_golden_schema_does() {
    // Each index here is in the newest golden schema, written the same way.
    let golden_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/golden");
    let newest = std::fs::read_dir(&golden_dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            let version: u32 = name.strip_prefix("schema_v")?.strip_suffix(".sql")?.parse().ok()?;
            Some((version, name))
        })
        .max()
        .unwrap();
    let golden = std::fs::read_to_string(golden_dir.join(newest.1)).unwrap();
    for line in mm_store::schema::LIST_TABLES.lines().filter(|l| l.starts_with("CREATE INDEX")) {
        let statement = line.replace("IF NOT EXISTS ", "");
        assert!(golden.lines().any(|g| g == statement), "not in the golden: {statement}");
    }
}
