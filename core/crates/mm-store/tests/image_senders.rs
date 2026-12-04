//! The senders whose images load without asking, as the database keeps them: the `image_senders` row of
//! `documents`, a list of addresses, written a version on from the last and read back whole or not at all.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::image_senders::ImageSenders;
use mm_mailbox::ports::ImageSendersStore;
use mm_store::mailbox_image_senders::ImageSendersDocument;
use mm_store::{Database, DbKey, Store};
use serde_json::{Map, Value, json};

const LIN: &str = "lin@example.test";
const NOOR: &str = "noor@studio.example.test";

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

fn document() -> (tempfile::TempDir, ImageSendersDocument, Arc<Database>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailmind.db");
    let key = DbKey::from_bytes([0x5e; 32]);
    Store::open(&path, &key).unwrap();
    let database = Arc::new(Database::new(path, key, Arc::new(Open)));
    database
        .read(|c| {
            c.execute_batch(
                "CREATE TABLE documents (name TEXT PRIMARY KEY, body TEXT NOT NULL, version INTEGER NOT NULL \
                 DEFAULT 1, changed_at TEXT NOT NULL)",
            )
        })
        .unwrap();
    (dir, ImageSendersDocument::new(database.clone(), Arc::new(Frozen)), database)
}

/// The document's row: its text, its version and when it changed.
fn row(database: &Database) -> Option<(String, i64, String)> {
    database
        .read(|c| {
            let mut rows = c.prepare("SELECT body, version, changed_at FROM documents WHERE name='image_senders'")?;
            let mut found = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            found.next().transpose()
        })
        .unwrap()
}

fn put(database: &Database, text: &str) {
    database
        .write(|c| {
            c.execute(
                "INSERT INTO documents(name, body, changed_at) VALUES('image_senders', ?, '2026-11-11T00:00:00+00:00')",
                [text],
            )
            .map(|_| ())
        })
        .unwrap();
}

fn asked(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

#[test]
fn none_kept_reads_as_nothing_and_a_change_that_makes_nothing_writes_nothing() {
    let (_dir, document, database) = document();
    assert_eq!(document.read().unwrap(), None);
    document.change(&mut |_| None).unwrap();
    assert_eq!(row(&database), None);
}

#[test]
fn what_a_change_makes_is_kept_a_version_on_at_the_clocks_time() {
    let (_dir, document, database) = document();
    document
        .change(&mut |kept| {
            assert_eq!(kept, None);
            Some(json!([LIN]))
        })
        .unwrap();
    let (body, version, changed_at) = row(&database).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([LIN]));
    assert_eq!((version, changed_at.starts_with("2026-11-02T")), (1, true));
    document
        .change(&mut |kept| {
            assert_eq!(kept, Some(json!([LIN])));
            Some(json!([LIN, NOOR]))
        })
        .unwrap();
    assert_eq!(document.read().unwrap(), Some(json!([LIN, NOOR])));
    assert_eq!(row(&database).unwrap().1, 2);
}

#[test]
fn text_that_wont_parse_reads_as_nothing_and_a_change_takes_its_place() {
    let (_dir, document, database) = document();
    put(&database, "{not json");
    assert_eq!(document.read().unwrap(), None);
    let senders = ImageSenders::new(Arc::new(ImageSendersDocument::new(database.clone(), Arc::new(Frozen))));
    assert!(!senders.allowed(Some(LIN)).unwrap());
    senders.change(&asked(json!({"address": LIN, "allow": true}))).unwrap();
    assert_eq!(document.read().unwrap(), Some(json!([LIN])));
    assert_eq!(row(&database).unwrap().1, 2);
}

#[test]
fn the_use_case_keeps_a_sorted_list_of_addresses_in_lowercase_and_writes_only_what_changes() {
    let (_dir, document, database) = document();
    let senders = ImageSenders::new(Arc::new(document));
    senders.change(&asked(json!({"address": NOOR, "allow": true}))).unwrap();
    senders.change(&asked(json!({"address": " Lin@Example.TEST ", "allow": true}))).unwrap();
    senders.change(&asked(json!({"address": LIN, "allow": true}))).unwrap();
    let (body, version, _) = row(&database).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([LIN, NOOR]));
    assert_eq!(version, 2);
    assert!(senders.allowed(Some("LIN@example.test")).unwrap());
    senders.change(&asked(json!({"address": LIN, "allow": false}))).unwrap();
    senders.change(&asked(json!({"address": LIN, "allow": false}))).unwrap();
    assert!(!senders.allowed(Some(LIN)).unwrap() && senders.allowed(Some(NOOR)).unwrap());
    assert_eq!(row(&database).unwrap().1, 3);
}

#[test]
fn a_list_written_indented_is_read_as_it_is() {
    let (_dir, document, database) = document();
    // Two addresses as the Python app wrote the document: indented by two spaces.
    put(&database, "[\n  \"lin@example.test\",\n  \"noor@studio.example.test\"\n]");
    assert_eq!(document.read().unwrap(), Some(json!([LIN, NOOR])));
    let senders = ImageSenders::new(Arc::new(document));
    assert!(senders.allowed(Some(NOOR)).unwrap());
}
