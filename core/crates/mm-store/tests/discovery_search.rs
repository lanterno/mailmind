//! A search's whole order, as a view takes it (`SearchIndex::search_order`): each message once, by the copy its row
//! shows, whether the search matches words or not.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_discovery::ports::{Apart, FolderRoles, SearchIndex, Searched};
use mm_discovery::query::QuerySpec;
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::discovery::DiscoveryStore;
use mm_store::{Database, DbKey};
use rusqlite::Connection;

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

/// Gmail's All Mail plays "all"; every other folder plays its own name.
#[derive(Debug)]
struct Roles;

impl FolderRoles for Roles {
    fn role(&self, _account: &str, folder: &str) -> String {
        self.role_by_name(folder)
    }

    fn role_by_name(&self, folder: &str) -> String {
        if folder == "[Gmail]/All Mail" { "all".to_owned() } else { folder.to_lowercase() }
    }
}

/// Seven issues of a newsletter, newest last; issues 2 and 5 have copies in the Archive and All Mail too, stored before
/// their Inbox copy, and the last mentions its word three times. All unread but one message from someone else.
const MAIL: &str = "
INSERT INTO messages (pk, account, kind, folder, uid, from_addr, from_name, subject, snippet, ts, message_key) VALUES
  (1, 'ada@example.test', 'imap', 'INBOX', 1, 'news@loom.example.test', 'The Loom', 'Quokka issue 1', 'quokka', 100, 1),
  (2, 'ada@example.test', 'imap', 'Archive', 2, 'news@loom.example.test', 'The Loom', 'Quokka issue 2', 'quokka', 200, 2),
  (3, 'ada@example.test', 'imap', '[Gmail]/All Mail', 3, 'news@loom.example.test', 'The Loom', 'Quokka issue 2', 'quokka', 200, 2),
  (4, 'ada@example.test', 'imap', 'INBOX', 4, 'news@loom.example.test', 'The Loom', 'Quokka issue 2', 'quokka', 200, 2),
  (5, 'ada@example.test', 'imap', 'INBOX', 5, 'news@loom.example.test', 'The Loom', 'Quokka issue 3', 'quokka', 300, 3),
  (6, 'ada@example.test', 'imap', 'INBOX', 6, 'news@loom.example.test', 'The Loom', 'Quokka issue 4', 'quokka', 400, 4),
  (7, 'ada@example.test', 'imap', '[Gmail]/All Mail', 7, 'news@loom.example.test', 'The Loom', 'Quokka issue 5', 'quokka', 500, 5),
  (8, 'ada@example.test', 'imap', 'Archive', 8, 'news@loom.example.test', 'The Loom', 'Quokka issue 5', 'quokka', 500, 5),
  (9, 'ada@example.test', 'imap', 'INBOX', 9, 'news@loom.example.test', 'The Loom', 'Quokka issue 6', 'quokka', 600, 6),
  (10, 'ada@example.test', 'imap', 'INBOX', 10, 'news@loom.example.test', 'The Loom', 'Quokka quokka issue 7', 'quokka', 700, 7),
  (11, 'ada@example.test', 'imap', 'INBOX', 11, 'mae@guild.example.test', 'Mae', 'Lunch', 'Thursday?', 650, 8);
UPDATE messages SET seen=1 WHERE pk=11;
INSERT INTO msg_fts (rowid, subject, from_name, from_addr, recipients, snippet, body_text)
  SELECT pk, subject, from_name, from_addr, '', snippet, '' FROM messages;
";

fn store() -> (tempfile::TempDir, DiscoveryStore) {
    store_of(|c| c.execute_batch(MAIL))
}

fn store_of(mail: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> (tempfile::TempDir, DiscoveryStore) {
    let dir = tempfile::tempdir().unwrap();
    let database =
        Arc::new(Database::new(dir.path().join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open)));
    database.ready(&Frozen).unwrap();
    database.write(mail).unwrap();
    (dir, DiscoveryStore::new(database, Arc::new(Frozen)))
}

/// Everything `q` finds, in the order a list shows it, by row number.
fn order(store: &DiscoveryStore, q: &str) -> Vec<i64> {
    let spec = QuerySpec::parse_with(q, |_| None);
    store.search_order(&spec, None, None, Apart::default(), &Roles).unwrap().unwrap()
}

#[test]
fn a_search_lists_a_message_once_by_its_inbox_copy_or_else_any_before_all_mails() {
    let (_dir, store) = store();
    for q in ["quokka", "issue", "is:unread"] {
        let mut found = order(&store, q);
        found.sort_unstable();
        // Seven issues, each once: the Inbox's copy of issue 2, the Archive's of issue 5 rather than All Mail's.
        assert_eq!(found, [1, 4, 5, 6, 8, 9, 10], "{q}");
    }
}

#[test]
fn a_search_for_words_lists_its_best_first_and_any_other_the_newest() {
    let (_dir, store) = store();
    assert_eq!(order(&store, "quokka"), [10, 9, 8, 6, 5, 4, 1], "best first");
    assert_eq!(order(&store, "issue"), [9, 8, 6, 5, 4, 1, 10], "each as good, the newest first, and then the longest");
    assert_eq!(order(&store, "is:unread"), [10, 9, 8, 6, 5, 4, 1]);
}

/// What a search leaves out as archived, of one newsletter with a copy in each of `folders` of an account of this kind.
fn listed(kind: &str, folders: &[&str]) -> Option<String> {
    let (_dir, store) = store_of(|c| {
        for (n, folder) in (1i64..).zip(folders) {
            c.execute(
                "INSERT INTO messages (pk, account, kind, folder, uid, from_addr, subject, ts, message_key) \
                 VALUES (?1, 'ada@example.test', ?2, ?3, ?1, 'news@loom.example.test', 'Issue 1', 100, 1)",
                rusqlite::params![n, kind, folder],
            )?;
        }
        Ok(())
    });
    let apart = Apart { playing: &["trash", "junk"], archived: true };
    let spec = QuerySpec::parse_with("is:unread", |_| None);
    let order = store.search_order(&spec, None, None, apart, &Roles).unwrap().unwrap();
    let at = Searched { account: None, thread: None, apart, roles: &Roles };
    let all: Vec<i64> = (1..).take(folders.len()).collect();
    let still: Vec<i64> = store.found(&spec, &at, &all).unwrap().unwrap().into_iter().flatten().map(|f| f.pk).collect();
    assert!(order.len() <= 1 && order.iter().all(|pk| still.contains(pk)), "a window finds what the order holds");
    assert_eq!(order.is_empty(), still.is_empty());
    order.first().map(|pk| folders[usize::try_from(*pk).unwrap() - 1].to_owned())
}

#[test]
fn what_is_archived_is_left_out_under_every_label_it_has() {
    for (kind, folders, shown) in [
        ("imap", &["INBOX"][..], Some("INBOX")),
        ("imap", &["Archive"], None),
        ("imap", &["Newsletters"], Some("Newsletters")),
        ("imap", &["Trash"], None),
        // Proton has all there is in All Mail, and lists a message under its labels, archived or not.
        ("proton", &["[Gmail]/All Mail", "INBOX", "Labels/Loom"], Some("INBOX")),
        ("proton", &["[Gmail]/All Mail", "Archive", "Labels/Loom"], None),
        ("proton", &["[Gmail]/All Mail", "Folders/Loom"], Some("Folders/Loom")),
        // Gmail's archive is the Inbox's label taken off, and the others stay.
        ("gmail", &["[Gmail]/All Mail", "INBOX", "Loom"], Some("INBOX")),
        ("gmail", &["[Gmail]/All Mail", "Loom"], None),
        ("gmail", &["Loom"], None),
    ] {
        assert_eq!(listed(kind, folders).as_deref(), shown, "{kind} {folders:?}");
    }
}
