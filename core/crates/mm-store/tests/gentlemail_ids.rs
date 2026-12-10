//! What a GentleMail account's connection keeps in the database (migration 53): the number each message the service
//! lists is given, the same each time and never another message's, under each account apart; the message each
//! Message-ID belongs to; and an old plain file of the connection's own, carried in once and deleted. Every database
//! and file is a new one in a temp directory, with fictional ids and addresses.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::gentlemail::{self, Imported, Listed};
use mm_store::{Database, DbKey};
use rusqlite::Connection;

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

/// Opens every file but those named.
#[derive(Debug, Default)]
struct Open(Vec<PathBuf>);

impl Outside for Open {
    fn open(&self, path: &Path) -> Result<(), Tripped> {
        if self.0.iter().any(|refused| refused == path) { Err(Tripped("refused".into())) } else { Ok(()) }
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

const KEY: [u8; 32] = [0x5e; 32];
const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";

fn made(dir: &Path, outside: Open) -> Database {
    let database = Database::new(dir.join("mailmind.db"), DbKey::from_bytes(KEY), Arc::new(outside));
    database.ready(&Frozen).unwrap();
    database
}

fn listed<'a>(ids: &[&'a str]) -> Vec<Listed<'a>> {
    ids.iter().map(|id| Listed { id, digest: None }).collect()
}

fn rows(database: &Database, sql: &str) -> Vec<(String, i64, String)> {
    database
        .read(|c| {
            let mut statement = c.prepare(sql)?;
            let mut found = Vec::new();
            for row in statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
                found.push(row?);
            }
            Ok(found)
        })
        .unwrap()
}

/// The plain SQLite file the connection kept before migration 53, as it made one.
fn old_file(path: &Path, uids: &[(i64, &str)], replies: &[(&[u8], &str)]) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS uids(uid INTEGER PRIMARY KEY AUTOINCREMENT, message TEXT NOT NULL UNIQUE); \
         CREATE TABLE IF NOT EXISTS replies(header_digest BLOB PRIMARY KEY, remote_id TEXT NOT NULL)",
    )
    .unwrap();
    for (uid, message) in uids {
        c.execute("INSERT INTO uids(uid, message) VALUES (?1, ?2)", rusqlite::params![uid, message]).unwrap();
    }
    for (digest, remote) in replies {
        c.execute("INSERT INTO replies(header_digest, remote_id) VALUES (?1, ?2)", rusqlite::params![digest, remote])
            .unwrap();
    }
}

#[test]
fn each_message_keeps_its_number_and_a_new_one_gets_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-a", "m-b"])).unwrap(), [1, 2]);
    // Listed again, in another order, with one new: the two keep theirs.
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-c", "m-b", "m-a"])).unwrap(), [3, 2, 1]);
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-a"])).unwrap(), [1]);
}

#[test]
fn each_account_numbers_its_own_messages() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-a", "m-b"])).unwrap(), [1, 2]);
    assert_eq!(gentlemail::number(&database, BEA, &listed(&["m-b", "m-z"])).unwrap(), [1, 2]);
    assert_eq!(
        rows(&database, "SELECT account, uid, message FROM gentlemail_uids ORDER BY account, uid"),
        [
            (ADA.to_owned(), 1, "m-a".to_owned()),
            (ADA.to_owned(), 2, "m-b".to_owned()),
            (BEA.to_owned(), 1, "m-b".to_owned()),
            (BEA.to_owned(), 2, "m-z".to_owned()),
        ]
    );
}

#[test]
fn a_message_id_seen_is_the_message_a_reply_answers_and_the_first_seen_stays() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    let digest = [7u8; 32];
    let first = [Listed { id: "m-a", digest: Some(&digest) }];
    gentlemail::number(&database, ADA, &first).unwrap();
    let again = [Listed { id: "m-b", digest: Some(&digest) }];
    gentlemail::number(&database, ADA, &again).unwrap();
    assert_eq!(gentlemail::answered(&database, ADA, &digest).unwrap().as_deref(), Some("m-a"));
    assert_eq!(gentlemail::answered(&database, BEA, &digest).unwrap(), None);
    assert_eq!(gentlemail::answered(&database, ADA, &[8u8; 32]).unwrap(), None);
}

#[test]
fn an_old_file_is_carried_in_once_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    let file = dir.path().join("old.sqlite3");
    let digest = [9u8; 32];
    old_file(&file, &[(1, "m-a"), (2, "m-b"), (5, "m-e")], &[(&digest, "m-b")]);
    assert_eq!(gentlemail::import(&database, ADA, &file).unwrap(), Imported::Carried { uids: 3, replies: 1 });
    assert!(!file.exists());
    // The numbers it gave stand, and the next is after its highest.
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-e", "m-a", "m-f"])).unwrap(), [5, 1, 6]);
    assert_eq!(gentlemail::answered(&database, ADA, &digest).unwrap().as_deref(), Some("m-b"));
    // Nothing of it went to another account.
    assert_eq!(gentlemail::number(&database, BEA, &listed(&["m-e"])).unwrap(), [1]);
    // Gone, it is nothing to carry.
    assert_eq!(gentlemail::import(&database, ADA, &file).unwrap(), Imported::Nothing);
}

#[test]
fn what_the_database_has_already_stands_over_an_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    gentlemail::number(&database, ADA, &listed(&["m-a"])).unwrap();
    let file = dir.path().join("old.sqlite3");
    old_file(&file, &[(1, "m-x"), (4, "m-a"), (7, "m-g")], &[]);
    gentlemail::import(&database, ADA, &file).unwrap();
    assert_eq!(gentlemail::number(&database, ADA, &listed(&["m-a", "m-g", "m-x"])).unwrap(), [1, 7, 8]);
}

#[test]
fn a_file_that_wont_read_is_left_where_it_is_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    let file = dir.path().join("old.sqlite3");
    std::fs::write(&file, b"not a database at all, and long enough to be read as one's header").unwrap();
    assert!(gentlemail::import(&database, ADA, &file).is_err());
    assert!(file.exists());
    assert_eq!(rows(&database, "SELECT account, uid, message FROM gentlemail_uids"), []);
}

#[test]
fn a_file_the_tripwire_refuses_is_neither_read_nor_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("old.sqlite3");
    let database = made(dir.path(), Open(vec![file.clone()]));
    old_file(&file, &[(1, "m-a")], &[]);
    assert!(gentlemail::import(&database, ADA, &file).is_err());
    assert!(file.exists());
    assert_eq!(rows(&database, "SELECT account, uid, message FROM gentlemail_uids"), []);
}

#[test]
fn an_account_forgotten_takes_its_numbers_and_message_ids_with_it() {
    use mm_accounts::ports::AccountMail;
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    let digest = [3u8; 32];
    gentlemail::number(&database, ADA, &[Listed { id: "m-a", digest: Some(&digest) }]).unwrap();
    gentlemail::number(&database, BEA, &listed(&["m-b"])).unwrap();
    database.forget(ADA).unwrap();
    assert_eq!(gentlemail::answered(&database, ADA, &digest).unwrap(), None);
    assert_eq!(
        rows(&database, "SELECT account, uid, message FROM gentlemail_uids"),
        [(BEA.to_owned(), 1, "m-b".to_owned())]
    );
}

#[test]
fn local_read_status_survives_reopen_until_the_service_accepts_it() {
    let dir = tempfile::tempdir().unwrap();
    let database = made(dir.path(), Open::default());
    let uid = gentlemail::number(&database, ADA, &listed(&["message-one"])).unwrap()[0];
    gentlemail::remember_read(&database, ADA, "message-one", Some(true)).unwrap();
    drop(database);
    let reopened = made(dir.path(), Open::default());
    assert_eq!(gentlemail::local_read(&reopened, ADA).unwrap().get(&uid), Some(&true));
    assert!(gentlemail::local_read(&reopened, BEA).unwrap().is_empty());
    gentlemail::remember_read(&reopened, ADA, "message-one", Some(false)).unwrap();
    assert_eq!(gentlemail::local_read(&reopened, ADA).unwrap().get(&uid), Some(&false));
    gentlemail::remember_read(&reopened, ADA, "message-one", None).unwrap();
    assert!(gentlemail::local_read(&reopened, ADA).unwrap().is_empty());
}
