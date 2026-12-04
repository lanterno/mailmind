//! `mailmind-server db compact` and `db rethread` (`mm_store::maintenance`) on fictional databases in temp folders:
//! each does its work on a database at this MailMind's version and leaves any other alone, and reports in counts
//! and sizes only.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::maintenance::{compact, rethread};
use mm_store::migrate::{BASE, Ready};
use mm_store::upgrade_check::Verdict;
use mm_store::{Database, DbKey};

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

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

/// In every row written here; no report may show it.
const MARK: &str = "quilt-pattern-7731";

fn database(folder: &Path) -> Database {
    Database::new(folder.join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open))
}

/// The database in `folder`, made at this MailMind's version.
fn made(folder: &Path) -> Database {
    let database = database(folder);
    assert_eq!(database.ready(&Frozen), Ok(Ready::Made));
    database
}

fn said(work: impl FnOnce(&mut dyn FnMut(&str)) -> Verdict) -> (Verdict, String) {
    let mut lines = Vec::new();
    let verdict = work(&mut |line| lines.push(line.to_owned()));
    (verdict, lines.join("\n"))
}

/// A message of ada's, in the store's own columns for threading.
fn message(database: &Database, uid: i64, id: &str, reply_to: Option<&str>, thread: Option<&str>) {
    database
        .write(|c| {
            c.execute(
                "INSERT INTO messages(account, kind, folder, uid, message_id, in_reply_to, thread_id, subject, \
                 from_addr, ts, message_key) VALUES ('ada@example.test', 'imap', 'INBOX', ?1, ?2, ?3, ?4, ?5, \
                 'lin@example.test', ?1, ?1)",
                rusqlite::params![uid, id, reply_to, thread, format!("{MARK} {uid}")],
            )
        })
        .unwrap();
}

fn threads(database: &Database) -> Vec<Option<String>> {
    database
        .read(|c| c.prepare("SELECT thread_id FROM messages ORDER BY uid")?.query_map([], |r| r.get(0))?.collect())
        .unwrap()
}

#[test]
fn compacting_gives_back_the_room_deleted_mail_left() {
    let folder = tempfile::tempdir().unwrap();
    let database = made(folder.path());
    database
        .write(|c| {
            for uid in 1..=400 {
                c.execute(
                    "INSERT INTO messages(account, kind, folder, uid, subject, snippet, message_key) \
                     VALUES ('ada@example.test', 'imap', 'INBOX', ?1, ?2, ?3, ?1)",
                    rusqlite::params![uid, format!("{MARK} {uid}"), "x".repeat(8_000)],
                )?;
            }
            c.execute("DELETE FROM messages WHERE uid > 3", [])
        })
        .unwrap();
    database.read(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))).unwrap();
    let before = std::fs::metadata(folder.path().join("mailmind.db")).unwrap().len();

    let (verdict, report) = said(|say| compact(&database, say));

    assert_eq!(verdict, Verdict::Passed, "{report}");
    let after = std::fs::metadata(folder.path().join("mailmind.db")).unwrap().len();
    assert!(after < before / 2, "{before} to {after}");
    assert!(report.starts_with("The database went from ") && report.ends_with(" of it was free."), "{report}");
    assert!(!report.contains(MARK) && !report.contains("example.test"), "{report}");
    // What was kept is still there, under the same key.
    let kept: i64 = database.read(|c| c.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))).unwrap();
    assert_eq!(kept, 3);
    // The write-ahead log is empty: the file is the whole database.
    let log = folder.path().join("mailmind.db-wal");
    assert!(!log.exists() || std::fs::metadata(log).unwrap().len() == 0);
}

#[test]
fn compacting_a_database_with_nothing_free_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let database = made(folder.path());
    let (verdict, report) = said(|say| compact(&database, say));
    assert_eq!(verdict, Verdict::Passed, "{report}");
    assert!(report.ends_with(": 0.0 MB of it was free."), "{report}");
}

#[test]
fn a_database_of_another_version_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let database = database(folder.path());
    // Made at the base, with no migration run: an older MailMind's.
    assert_eq!(database.ready_with(&Frozen, &[]), Ok(Ready::Made));
    database.read(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))).unwrap();
    let bytes = std::fs::read(folder.path().join("mailmind.db")).unwrap();
    for work in [compact, rethread] {
        let (verdict, report) = said(|say| work(&database, say));
        assert_eq!(verdict, Verdict::CannotRun);
        assert!(report.starts_with(&format!("The database is at version {BASE}, and this MailMind's is ")), "{report}");
        assert!(report.ends_with("Nothing changed."), "{report}");
    }
    assert_eq!(std::fs::read(folder.path().join("mailmind.db")).unwrap(), bytes);
}

#[test]
fn with_no_database_there_is_nothing_to_work_on_and_none_is_made() {
    let folder = tempfile::tempdir().unwrap();
    for work in [compact, rethread] {
        let (verdict, report) = said(|say| work(&database(folder.path()), say));
        assert_eq!((verdict, report.as_str()), (Verdict::CannotRun, "No database to work on."));
    }
    assert!(!folder.path().join("mailmind.db").exists());
}

#[test]
fn rethreading_joins_a_reply_to_what_it_answers_and_moves_what_was_kept_under_its_old_thread() {
    let folder = tempfile::tempdir().unwrap();
    let database = made(folder.path());
    message(&database, 1, "<a@example.test>", None, Some("rf:one"));
    message(&database, 2, "<b@example.test>", Some("<a@example.test>"), Some("rf:two"));
    message(&database, 3, "<c@example.test>", None, None);
    database
        .write(|c| {
            c.execute(
                "INSERT INTO muted(account, thread_id, muted_at) VALUES ('ada@example.test', 'rf:two', 'now')",
                [],
            )
        })
        .unwrap();

    let (verdict, report) = said(|say| rethread(&database, say));

    assert_eq!(verdict, Verdict::Passed, "{report}");
    let now = threads(&database);
    assert!(now[0].is_some() && now[0] == now[1], "{now:?}");
    assert!(now[2].is_some() && now[2] != now[0], "{now:?}");
    let muted: Vec<String> =
        database.read(|c| c.prepare("SELECT thread_id FROM muted")?.query_map([], |r| r.get(0))?.collect()).unwrap();
    assert_eq!(muted, [now[0].clone().unwrap()]);
    let links: i64 = database.read(|c| c.query_row("SELECT COUNT(*) FROM thread_links", [], |r| r.get(0))).unwrap();
    assert!(links >= 3, "{links}");
    assert!(report.starts_with("Regrouped 3 messages in 1 account: "), "{report}");
    assert!(!report.contains(MARK) && !report.contains("example.test"), "{report}");

    // Asked again, it finds every copy where it belongs.
    let (verdict, report) = said(|say| rethread(&database, say));
    assert_eq!(
        (verdict, report.as_str()),
        (Verdict::Passed, "Regrouped 3 messages in 1 account: 0 changed conversation.")
    );
    assert_eq!(threads(&database), now);
}

#[test]
fn rethreading_no_mail_is_done_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let database = made(folder.path());
    let (verdict, report) = said(|say| rethread(&database, say));
    assert_eq!(
        (verdict, report.as_str()),
        (Verdict::Passed, "Regrouped 0 messages in 0 accounts: 0 changed conversation.")
    );
}
