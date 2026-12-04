//! Stored mail sorted again once under a newer classifier (#20), as the store does it: each batch read and written in
//! one block, the bucket, how sure and why put in place with junk said again, and the classifier's version kept in the
//! `classifier` document, so the next start sorts nothing.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_curation::classifier::VERSION;
use mm_curation::ports::Resorting;
use mm_curation::resort::once;
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::curation::CurationStore;
use mm_store::migrate::Ready;
use mm_store::{Database, DbKey};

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

/// (pk, from, subject, bucket, reason, is_junk, list_unsub_method) as ingest left each.
type Row = (i64, &'static str, &'static str, &'static str, &'static str, i64, Option<&'static str>);

const ROWS: [Row; 4] = [
    // Sorted under the patterns found inside longer words: a hospitality business as a hospital, a recycler as fraud.
    (
        1,
        "lin@grand-hospitality.example",
        "hi",
        "personal/protected",
        "government/education/medical/financial domain",
        0,
        Some("none"),
    ),
    (2, "lin@gmail.com", "a recycler", "spam/scam", "fraud/MLM pattern", 1, Some("none")),
    // A rule decided this one, and the classifier makes the same of the last.
    (3, "lin@grand-hospitality.example", "hi", "personal/protected", "kept by rule (sender)", 0, Some("none")),
    (
        4,
        "lin@cityhospital.example",
        "hi",
        "personal/protected",
        "government/education/medical/financial domain",
        0,
        Some("none"),
    ),
];

fn database(dir: &Path) -> Arc<Database> {
    let database = Database::new(dir.join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
    assert_eq!(database.ready(&Frozen), Ok(Ready::Made));
    database
        .write(|c| {
            for (pk, from, subject, bucket, reason, junk, method) in ROWS {
                c.execute(
                    "INSERT INTO messages (pk, account, kind, folder, uid, from_addr, subject, bucket, confidence, \
                     reason, is_junk, list_unsub_method) VALUES (?, 'ada@example.test', 'imap', 'INBOX', ?, ?, ?, ?, \
                     'high', ?, ?, ?)",
                    rusqlite::params![pk, pk, from, subject, bucket, reason, junk, method],
                )?;
            }
            Ok(())
        })
        .unwrap();
    Arc::new(database)
}

fn sorted(database: &Database) -> Vec<(i64, String, String, String, i64)> {
    database
        .read(|c| {
            c.prepare("SELECT pk, bucket, confidence, reason, is_junk FROM messages ORDER BY pk")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect()
        })
        .unwrap()
}

#[test]
fn mail_sorted_under_an_older_classifier_is_sorted_again_once() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let store = CurationStore::new(database.clone(), Arc::new(Frozen));
    assert_eq!(store.sorted_under().unwrap(), 1, "a database that says none was sorted under the first");
    assert_eq!(once(&store, &store).unwrap(), Some(2));
    let protected = "government/education/medical/financial domain".to_owned();
    assert_eq!(
        sorted(&database),
        [
            (1, "other/personal-ish".into(), "low".into(), "unclassified \u{2014} review".into(), 0),
            (2, "other/personal-ish".into(), "med".into(), "person on a personal mailbox".into(), 0),
            (3, "personal/protected".into(), "high".into(), "kept by rule (sender)".into(), 0),
            (4, "personal/protected".into(), "high".into(), protected, 0),
        ]
    );
    assert_eq!(store.sorted_under().unwrap(), VERSION);

    // The next start finds it sorted, and changes nothing, a row put back as it was included.
    database.write(|c| c.execute("UPDATE messages SET bucket='spam/scam', is_junk=1 WHERE pk=2", [])).unwrap();
    assert_eq!(once(&store, &store).unwrap(), None);
    assert_eq!(sorted(&database)[1].1, "spam/scam");
}

#[test]
fn a_batch_reads_past_the_last_pk_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let store = CurationStore::new(database, Arc::new(Frozen));
    let sort = |_: &mm_curation::ports::Classified| None;
    assert_eq!(store.resort(0, 3, &sort).unwrap(), Some((3, 0)));
    assert_eq!(store.resort(3, 3, &sort).unwrap(), Some((4, 0)));
    assert_eq!(store.resort(4, 3, &sort).unwrap(), None);
}
