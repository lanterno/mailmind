//! A folder renamed, as the store follows it: whatever names it, or a folder inside it, goes by the new name, its mail
//! and what was set aside of it, how far it is read, and what the change queue has to ask of it or take back; nothing
//! of another folder does, nor of another account's of the same name.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::folder_changes::FolderStore;
use mm_store::{Database, DbKey};

const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";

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

/// One of everything that names `account`'s `folder`.
const NAMED: &str = "
INSERT INTO message_identity(account, identity) VALUES(?1, ?2);
INSERT INTO messages(account, kind, folder, uid, message_key)
  SELECT account, 'imap', ?2, 1, key FROM message_identity WHERE account=?1 AND identity=?2;
INSERT INTO sync_state(account, folder) VALUES(?1, ?2);
INSERT INTO tasks(account, message_key, folder, title, created_at)
  SELECT account, key, ?2, 'Call back', '' FROM message_identity WHERE account=?1 AND identity=?2;
INSERT INTO program_changes(program, name, kind, account, at, folder) VALUES('p', 'watcher', 'move', ?1, '', ?2);
INSERT INTO snoozes(message_key, folder, until)
  SELECT key, ?2, 0 FROM message_identity WHERE account=?1 AND identity=?2;
INSERT INTO mail_commands(account, idempotency_key, kind, src_folder, dest, params, outcome, created_at)
  VALUES(?1, ?1 || ?2, 'move', ?2, ?2, '{}', json_object('copy', json_object('folder', ?2, 'uid', 7)), '');
INSERT INTO undo_entries(entry, created_at)
  SELECT json_object('kind', 'mute', 'unread', json_array(json_array(key, ?2)), 'member', json_array(key, ?2)), ''
  FROM message_identity WHERE account=?1 AND identity=?2;
";

/// The folders each place names of `account`'s, in order.
const WHERE: [&str; 10] = [
    "SELECT folder FROM messages WHERE account=?",
    "SELECT folder FROM sync_state WHERE account=?",
    "SELECT folder FROM tasks WHERE account=?",
    "SELECT folder FROM program_changes WHERE account=?",
    "SELECT folder FROM snoozes JOIN message_identity ON key=message_key WHERE account=?",
    "SELECT src_folder FROM mail_commands WHERE account=?",
    "SELECT dest FROM mail_commands WHERE account=?",
    "SELECT json_extract(outcome, '$.copy.folder') FROM mail_commands WHERE account=?",
    "SELECT json_extract(entry, '$.unread[0][1]') FROM undo_entries \
     JOIN message_identity ON key=json_extract(entry, '$.unread[0][0]') WHERE account=?",
    "SELECT json_extract(entry, '$.member[1]') FROM undo_entries \
     JOIN message_identity ON key=json_extract(entry, '$.member[0]') WHERE account=?",
];

fn named(database: &Database, account: &str, sql: &str) -> Vec<String> {
    database.read(|c| c.prepare(&format!("{sql} ORDER BY 1"))?.query_map([account], |r| r.get(0))?.collect()).unwrap()
}

/// A database in a folder of its own, at the newest schema.
fn made() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let database = Database::new(dir.path().join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
    database.ready(&Frozen).unwrap();
    (dir, database)
}

#[test]
fn everything_that_names_it_goes_by_its_new_name() {
    let (_dir, database) = made();
    for (account, folder) in [(ADA, "Clients"), (ADA, "Clients/Old"), (ADA, "Clients of Bea"), (BEA, "Clients")] {
        database
            .write(|c| {
                for sql in NAMED.split_inclusive(';').filter(|sql| !sql.trim().is_empty()) {
                    c.execute(sql, [account, folder])?;
                }
                Ok(())
            })
            .unwrap();
    }
    // Of a folder of the new name that another client deleted, its row is here still, at the UID of one that comes.
    let stale = "INSERT INTO messages(account, kind, folder, uid) VALUES(?, 'imap', 'Customers', 1)";
    database.write(|c| c.execute(stale, [ADA])).unwrap();
    database.rename_folder(ADA, "Clients", "Customers", Some("/"), 1_793_620_800).unwrap();
    for sql in WHERE {
        assert_eq!(named(&database, ADA, sql), ["Clients of Bea", "Customers", "Customers/Old"], "{sql}");
        assert_eq!(named(&database, BEA, sql), ["Clients"], "{sql}");
    }
}

/// Every column named for a folder is one whose rename is held here, but a draft's: that is its account's Drafts, which
/// no one renames here.
#[test]
fn no_other_column_names_a_folder() {
    let (_dir, database) = made();
    let sql = "SELECT t.name || '.' || c.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c \
               WHERE t.type='table' AND c.name LIKE '%folder%' ORDER BY 1";
    let named: Vec<String> =
        database.read(|c| c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()).unwrap();
    assert_eq!(
        named,
        [
            "drafts.folder",
            "mail_commands.src_folder",
            "messages.folder",
            "program_changes.folder",
            "snoozes.folder",
            "sync_state.folder",
            "tasks.folder",
        ]
    );
}
