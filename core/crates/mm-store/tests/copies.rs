//! The row a name finds now (`copies`): the very copy it names, and for a message any copy left of it, the nearest
//! first.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_kernel::seams::{Outside, Tripped};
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

/// Message 1 in the Inbox twice (a list's copy beside the one sent straight) and in the Archive; message 2 in the Inbox
/// on its way out; message 3 only in the Archive.
const ROWS: &str = "
INSERT INTO messages (pk, account, kind, folder, uid, message_key, pending_removal) VALUES
  (10, 'ada@example.test', 'imap', 'INBOX', 7, 1, NULL),
  (11, 'ada@example.test', 'imap', 'INBOX', 8, 1, NULL),
  (12, 'ada@example.test', 'imap', 'Archive', 3, 1, NULL),
  (13, 'ada@example.test', 'imap', 'INBOX', 9, 2, 41),
  (14, 'ada@example.test', 'imap', 'Archive', 4, 3, NULL);
";

fn database(dir: &Path) -> Database {
    let key = DbKey::from_bytes([0x5e; 32]);
    let path = dir.join("mailmind.db");
    Store::open(&path, &key).unwrap().create_list_tables().unwrap();
    let database = Database::new(path, key, Arc::new(Open));
    database.read(|c| c.execute_batch(ROWS)).unwrap();
    database
}

#[test]
fn a_copy_is_the_one_at_its_uid_or_the_only_one_there() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let copy = |key: i64, folder: &str, uid: Option<i64>| {
        database.read(|c| mm_store::copies::copy_pk(c, key, folder, uid)).unwrap()
    };
    assert_eq!(copy(1, "INBOX", Some(7)), Some(10));
    assert_eq!(copy(1, "INBOX", Some(3)), None, "that uid is another folder's");
    assert_eq!(copy(1, "INBOX", None), None, "there are two, and no guess");
    assert_eq!(copy(1, "Archive", None), Some(12));
}

#[test]
fn a_message_is_its_copy_named_else_one_in_that_folder_else_any() {
    let dir = tempfile::tempdir().unwrap();
    let database = database(dir.path());
    let message = |key: i64, folder: &str, uid: i64| {
        database.read(|c| mm_store::copies::message_pk(c, key, Some(folder), Some(uid))).unwrap()
    };
    assert_eq!(message(1, "INBOX", 7), Some(10));
    assert_eq!(message(1, "INBOX", 99), Some(11), "the newest there");
    assert_eq!(message(3, "INBOX", 9), Some(14), "it is in the Archive");
    assert_eq!(message(2, "INBOX", 9), Some(13), "on its way out, and still the message");
    assert_eq!(message(4, "INBOX", 1), None, "no such message");
}
