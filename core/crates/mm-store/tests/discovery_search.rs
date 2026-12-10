//! A search's whole order, as a view takes it (`SearchIndex::search_order`): the copies its pages list, in their order,
//! one a message, whether the search matches words or not.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_discovery::ports::{FolderRoles, SearchIndex};
use mm_discovery::query::QuerySpec;
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::discovery::DiscoveryStore;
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
    let dir = tempfile::tempdir().unwrap();
    let database =
        Arc::new(Database::new(dir.path().join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open)));
    database.ready(&Frozen).unwrap();
    database.write(|c| c.execute_batch(MAIL)).unwrap();
    (dir, DiscoveryStore::new(database, Arc::new(Frozen)))
}

/// Every copy `q`'s pages list, two at a time, by row number.
fn paged(store: &DiscoveryStore, spec: &QuerySpec) -> Vec<i64> {
    let mut pks = Vec::new();
    for offset in (0..).step_by(2) {
        let page = store.search(spec, None, 2, offset, None, &[], &Roles).unwrap().unwrap();
        pks.extend(page.iter().take(2).map(|f| f.pk));
        if page.len() <= 2 {
            return pks;
        }
    }
    unreachable!()
}

#[test]
fn a_searchs_order_is_every_copy_its_pages_list_one_a_message() {
    let (_dir, store) = store();
    for q in ["quokka", "issue", "is:unread"] {
        let spec = QuerySpec::parse_with(q, |_| None);
        let order = store.search_order(&spec, None, None, &[], &Roles).unwrap().unwrap();
        assert_eq!(order, paged(&store, &spec), "{q}");
        // Seven issues, each once: the Inbox's copy of issue 2, the Archive's of issue 5 rather than All Mail's.
        assert_eq!(order.len(), 7, "{q}");
        assert!(order.contains(&4) && order.contains(&8) && ![2, 3, 7, 11].iter().any(|pk| order.contains(pk)), "{q}");
    }
    // Matching no words, newest first.
    let newest = QuerySpec::parse_with("is:unread", |_| None);
    assert_eq!(store.search_order(&newest, None, None, &[], &Roles).unwrap().unwrap(), vec![10, 9, 8, 6, 5, 4, 1]);
}
