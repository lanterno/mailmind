//! What MailMind's MCP server reads and keeps of the database: mail in the accounts asked for and no other, the keys
//! since a cursor with those that left and came back, the consumers' document, and a record of calls that stays out of
//! the trails a person reads.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use mm_curation::ports::AuditTrail;
use mm_discovery::ports::FolderRoles;
use mm_discovery::query::QuerySpec;
use mm_kernel::seams::{Clock, Moment, Outside, Secret, Tripped};
use mm_mailbox::command::idempotency_key;
use mm_mcp::arrivals::{Asked, Cursor, since};
use mm_mcp::changes::{DRAFT, DRAFT_DELETED, MARK, MOVE, key};
use mm_mcp::consumers::{Consumers, May, New};
use mm_mcp::ports::{
    CallTrail, ChangeRecord, ConsumerDocument, DraftNow, FolderSync, Header, Held, Made, Mark, Marked, Move, Moved,
    NewChange, Scan, StoredMail,
};
use mm_store::curation::CurationStore;
use mm_store::mcp::McpRecords;
use mm_store::{Database, DbKey};

const ADA: &str = "ada@example.test";
const BOB: &str = "bob@example.test";
const NOW: i64 = 1_793_620_800;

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

/// A clock a test moves by hand, in days.
#[derive(Debug, Default)]
struct Days(AtomicI64);

impl Clock for Days {
    fn now(&self) -> Moment {
        Moment::from_micros((NOW + self.0.load(Ordering::SeqCst) * 86_400) * 1_000_000)
    }
}

/// All Mail plays "all"; every other folder plays its own name.
#[derive(Debug)]
struct Roles;

impl FolderRoles for Roles {
    fn role(&self, _account: &str, folder: &str) -> String {
        self.role_by_name(folder)
    }

    fn role_by_name(&self, folder: &str) -> String {
        if folder == "All Mail" { "all".to_owned() } else { folder.to_lowercase() }
    }
}

/// Ada's message 1 is in All Mail and the Inbox, and 2 in the Archive; Bob's 3 is in his Inbox. Ada's 4 is on its way
/// out of her Inbox, and 5 has gone. Messages 1, 2 and 4 are one conversation, and so is Bob's, under the same name.
const MAIL: &str = "
INSERT INTO message_identity (key, account, identity, gone_at) VALUES
  (1, 'ada@example.test', '<1@x>', NULL), (2, 'ada@example.test', '<2@x>', NULL),
  (3, 'bob@example.test', '<3@x>', NULL), (4, 'ada@example.test', '<4@x>', NULL),
  (5, 'ada@example.test', '<5@x>', 1793620000);
INSERT INTO messages (pk, account, kind, folder, uid, from_addr, from_name, subject, snippet, ts, date_iso,
                      message_key, message_id, thread_id, seen, has_attach, pending_removal, body_text) VALUES
  (10, 'ada@example.test', 'imap', 'INBOX', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 100, 'd1', 1, '<1@x>', 't', 1, 1, NULL, 'One  two' || char(13,10,13,10,13,10) || 'three'),
  (11, 'ada@example.test', 'imap', 'All Mail', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 100, 'd1', 1, '<1@x>', 't', 1, 1, NULL, NULL),
  (12, 'ada@example.test', 'imap', 'Archive', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 200, 'd2', 2, '<2@x>', 't', 0, 0, NULL, NULL),
  (13, 'bob@example.test', 'imap', 'INBOX', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 300, 'd3', 3, '<3@x>', 't', 0, 0, NULL, NULL),
  (14, 'ada@example.test', 'imap', 'INBOX', 4, 'mae@example.test', 'Mae', 'Quokka', 'q', 400, 'd4', 4, '<4@x>', 't', 0, 0, 7, NULL);
INSERT INTO msg_fts (rowid, subject, from_name, from_addr, recipients, snippet, body_text)
  SELECT pk, subject, from_name, from_addr, '', snippet, '' FROM messages;
INSERT INTO sync_state (account, folder, last_sync, last_ok_ts, last_error_kind) VALUES
  ('ada@example.test', 'INBOX', '2026-11-01T00:00:00+00:00', '2026-11-02T00:00:00+00:00', 'unreachable'),
  ('ada@example.test', 'Trash', '2026-11-01T00:00:00+00:00', NULL, NULL),
  ('bob@example.test', 'INBOX', NULL, NULL, NULL);
";

struct World {
    _dir: tempfile::TempDir,
    database: Arc<Database>,
    clock: Arc<Days>,
    records: Arc<McpRecords>,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let database =
        Arc::new(Database::new(dir.path().join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open)));
    let clock = Arc::new(Days::default());
    database.ready(&*clock).unwrap();
    database.write(|c| c.execute_batch(MAIL)).unwrap();
    let records = Arc::new(McpRecords::new(database.clone(), clock.clone()));
    World { _dir: dir, database, clock, records }
}

impl World {
    fn run(&self, sql: &str) {
        self.database.write(|c| c.execute_batch(sql)).unwrap();
    }
}

fn of(accounts: &[&str]) -> Vec<String> {
    accounts.iter().map(|one| (*one).to_owned()).collect()
}

fn keys(headers: &[Header]) -> Vec<i64> {
    headers.iter().map(|one| one.key).collect()
}

#[test]
fn a_message_is_read_as_its_inbox_copy_in_the_accounts_asked_alone() {
    let world = world();
    let (row, one) = world.database.newest_copy(&of(&[ADA]), 1).unwrap().unwrap();
    assert_eq!((row, one.folder.as_str(), one.seen, one.has_attachments), (10, "INBOX", true, true));
    assert_eq!((one.message_id.as_deref(), one.date.as_deref(), one.ts), (Some("<1@x>"), Some("d1"), Some(100)));
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 3).unwrap(), None);
    assert_eq!(world.database.newest_copy(&[], 1).unwrap(), None);
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 5).unwrap(), None);
    // One on its way out is still the message, until another copy is there.
    let (row, leaving) = world.database.newest_copy(&of(&[ADA]), 4).unwrap().unwrap();
    assert!(row == 14 && leaving.leaving && !one.leaving);
    world.run(
        "INSERT INTO messages (pk, account, kind, folder, uid, message_key) \
         VALUES (15, 'ada@example.test', 'imap', 'Trash', 9, 4)",
    );
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 4).unwrap().unwrap().0, 15);
    assert_eq!(keys(&world.database.at(&of(&[ADA]), &[12, 13, 10, 99]).unwrap()), [2, 1]);
}

#[test]
fn a_search_finds_each_message_once_in_the_accounts_asked_alone() {
    let world = world();
    let search = |q: &str, accounts: &[&str], limit, offset| {
        let spec = QuerySpec::parse_with(q, |_| None);
        let found = world.database.mcp_search(&spec, &of(accounts), limit, offset, &Roles).unwrap();
        found.map(|found| (keys(&found.headers), found.more))
    };
    for q in ["quokka", "is:unread", "from:mae"] {
        let (found, _) = search(q, &[ADA], 10, 0).unwrap();
        assert!(!found.contains(&3), "{q}: {found:?}");
    }
    assert_eq!(search("quokka", &[ADA], 10, 0), Some((vec![2, 1], false)));
    assert_eq!(search("quokka", &[ADA], 1, 0), Some((vec![2], true)));
    assert_eq!(search("quokka", &[ADA], 1, 1), Some((vec![1], false)));
    assert_eq!(search("is:unread", &[ADA, BOB], 10, 0), Some((vec![3, 2], false)));
    assert_eq!(search("has:attachment", &[ADA, BOB], 10, 0), Some((vec![1], false)));
    assert_eq!(search("account:bob@example.test", &[ADA], 10, 0), Some((vec![], false)));
    for q in ["quokka", "is:unread"] {
        assert_eq!(search(q, &[], 10, 0), Some((vec![], false)), "{q}");
    }
}

#[test]
fn a_conversation_is_its_accounts_messages_oldest_first_each_once() {
    let world = world();
    let (said, many) = world.database.conversation(ADA, "t", 10).unwrap();
    let told: Vec<(i64, &str)> = said.iter().map(|one| (one.header.key, one.header.folder.as_str())).collect();
    assert_eq!((told, many), (vec![(1, "INBOX"), (2, "Archive"), (4, "INBOX")], 3));
    assert_eq!((said[0].text.as_deref(), &said[1].text), (Some("One two\n\nthree"), &None));
    let (said, many) = world.database.conversation(ADA, "t", 2).unwrap();
    assert_eq!((said.iter().map(|one| one.header.key).collect::<Vec<_>>(), many), (vec![2, 4], 3));
    assert_eq!(world.database.conversation(BOB, "none", 2).unwrap(), (vec![], 0));
}

#[test]
fn a_scan_gives_the_keys_above_with_those_gone_and_those_on_their_way_out() {
    let world = world();
    let accounts = of(&[ADA]);
    let scan = Scan { accounts: &accounts, after: 1, limit: 10, owed: &[1, 3, 5, 77], since: None };
    let found = world.database.scan(&scan).unwrap();
    let told: Vec<(i64, bool)> = found.above.iter().map(|slot| (slot.key, slot.header.is_some())).collect();
    assert_eq!(told, [(2, true), (4, true), (5, false)]);
    assert_eq!(found.above[2].gone_at, Some(1_793_620_000));
    assert_eq!(found.owed.iter().map(|slot| slot.key).collect::<Vec<_>>(), [1, 5], "another account's is not told");
    assert_eq!(found.newest.unwrap(), (5, mm_mcp::arrivals::witness(ADA, "<5@x>")));
    assert_eq!(found.witness, Some(mm_mcp::arrivals::witness(ADA, "<1@x>")));
    let theirs = world.database.scan(&Scan { after: 3, ..scan.clone() }).unwrap();
    assert_eq!(theirs.witness, None, "who another account's key is, right or wrong, isn't told");
    let some = world.database.scan(&Scan { limit: 1, owed: &[], ..scan.clone() }).unwrap();
    assert_eq!(some.above.len(), 1);
    // Dated since 300: message 4, and 5, which has no copy to read a date of.
    let dated = world.database.scan(&Scan { since: Some(300), ..scan.clone() }).unwrap();
    assert_eq!(dated.above.iter().map(|slot| slot.key).collect::<Vec<_>>(), [4, 5]);
    world.run("UPDATE messages SET ts=0 WHERE pk=12");
    assert_eq!(world.database.scan(&Scan { since: Some(300), ..scan }).unwrap().above[0].key, 2);
    let none = world.database.scan(&Scan { accounts: &[], after: 0, limit: 10, owed: &[1], since: None }).unwrap();
    assert_eq!(none, mm_mcp::ports::Scanned::default());
}

#[test]
fn mail_deleted_in_another_client_is_told_once_its_trash_is_read() {
    let world = world();
    let accounts = of(&[ADA]);
    let ask = |cursor: Option<&Cursor>| {
        since(&*world.database, Asked { accounts: &accounts, cursor, since: None, limit: 50 }).unwrap()
    };
    let start = ask(None).cursor;
    world.run(
        "INSERT INTO message_identity (key, account, identity, gone_at) VALUES (6, 'ada@example.test', '<6@x>', 1793620700)",
    );
    let between = ask(Some(&start));
    assert_eq!((keys(&between.headers), between.cursor.passed, between.cursor.owed.clone()), (vec![], 6, vec![6]));
    world.run(
        "UPDATE message_identity SET gone_at=NULL WHERE key=6; \
         INSERT INTO messages (account, kind, folder, uid, message_key) VALUES ('ada@example.test', 'imap', 'Trash', 3, 6)",
    );
    let then = ask(Some(&between.cursor));
    assert_eq!((keys(&then.headers), then.headers[0].folder.as_str()), (vec![6], "Trash"));
    assert_eq!(keys(&ask(Some(&then.cursor)).headers), Vec::<i64>::new());
}

#[test]
fn each_folders_sync_is_told_for_the_accounts_asked() {
    let world = world();
    let sync = |folder: &str, at: &str, failing: Option<&str>| FolderSync {
        account: ADA.to_owned(),
        folder: folder.to_owned(),
        synced_at: Some(at.to_owned()),
        failing: failing.map(str::to_owned),
    };
    assert_eq!(
        world.database.syncs(&of(&[ADA])).unwrap(),
        [
            sync("INBOX", "2026-11-02T00:00:00+00:00", Some("unreachable")),
            sync("Trash", "2026-11-01T00:00:00+00:00", None)
        ]
    );
    assert_eq!(world.database.syncs(&[]).unwrap(), []);
}

#[test]
fn the_consumers_are_kept_and_changed_in_their_document() {
    let world = world();
    let consumers = Consumers::new(world.records.clone());
    assert_eq!(consumers.all().unwrap().len(), 0);
    consumers
        .add(&New {
            id: "c1",
            name: "watcher",
            token: &Secret::new("a-token".to_owned()),
            accounts: &of(&[ADA]),
            trash: true,
            may: May::default(),
            created: "now",
        })
        .unwrap();
    assert_eq!(Consumers::new(world.records.clone()).with_token("a-token").unwrap().unwrap().id, "c1");
    let kept = world.records.read().unwrap().unwrap();
    assert!(!kept.contains("a-token"));
    assert!(consumers.revoke("watcher").unwrap());
    assert_eq!(consumers.with_token("a-token").unwrap(), None);
}

#[test]
fn calls_are_recorded_for_thirty_days_and_kept_from_the_trails_a_person_reads() {
    let world = world();
    world.run("INSERT INTO audit_events (trail, ts, body) VALUES ('sweep', '2026-01-01T00:00:00+00:00', '{\"kind\":\"sweep\"}')");
    world.records.called("c1", "search_mail").unwrap();
    world.clock.0.store(1, Ordering::SeqCst);
    world.records.called("c1", "new_mail").unwrap();
    world.records.called("c2", "new_mail").unwrap();
    let last = world.records.last_calls().unwrap();
    assert_eq!((last.len(), &last["c1"]), (2, &mm_kernel::when::iso(world.clock.now())));
    let kept = || -> i64 {
        world
            .database
            .read(|c| c.query_row("SELECT COUNT(*) FROM audit_events WHERE trail='mcp'", [], |r| r.get(0)))
            .unwrap()
    };
    assert_eq!(kept(), 3);
    world.clock.0.store(31, Ordering::SeqCst);
    world.records.called("c2", "new_mail").unwrap();
    assert_eq!(kept(), 3, "the first, past thirty days old, is gone");
    let trail = CurationStore::new(world.database.clone(), world.clock.clone());
    let (read, more) = trail.newest(10).unwrap();
    assert_eq!((read, more), (vec![serde_json::json!({"kind": "sweep"})], false), "the sweep's stays, however old");
}

impl World {
    /// Record a change by the program `program`, on `day`, of the draft `origin` first made, as many an hour as may be.
    fn change(&self, program: &str, kind: &str, origin: Option<i64>, day: &str) -> i64 {
        let at = format!("{day}T12:00:00+00:00");
        let new = NewChange { program, name: "watcher", kind, account: ADA, origin, mark: None, moved: None, at: &at };
        let begun = self.records.begin(&[new], &format!("{day}T11:00:00+00:00"), 100, "2026-11-01");
        begun.unwrap().unwrap()[0]
    }

    /// A draft first saved by change `first`, and last under `last`.
    fn draft(&self, id: i64, first: &str, last: &str) {
        self.run(&format!(
            "INSERT INTO drafts (id, account, subject, version, idempotency_key, saved_by, in_reply_to) \
             VALUES ({id}, '{ADA}', 'Plans', 3, '{first}', '{last}', '<1@x>')"
        ));
    }

    /// The draft the change numbered `id` first saved.
    fn made(&self, id: i64) -> Option<DraftNow> {
        match self.records.numbered(id).unwrap().unwrap().made {
            Made::Draft(draft) => draft,
            made => panic!("{made:?} is no draft"),
        }
    }

    fn recorded(&self) -> i64 {
        self.database.read(|c| c.query_row("SELECT COUNT(*) FROM program_changes", [], |r| r.get(0))).unwrap()
    }
}

#[test]
fn a_draft_is_a_programs_by_the_change_that_first_saved_it_and_the_persons_once_they_save_it() {
    let world = world();
    let one = world.change("c1", DRAFT, None, "2026-11-02");
    let (first, second) = (key(one), world.change("c1", DRAFT, Some(one), "2026-11-03"));
    world.draft(7, &first, &key(second));
    world.draft(8, "a-composers-own", "a-composers-own");
    world.run("INSERT INTO drafts (id, account) VALUES (9, 'ada@example.test')");
    let its = world.records.draft("c1", 7).unwrap().unwrap();
    assert_eq!((its.id, its.origin, its.account.as_str(), its.version), (7, one, ADA, 3));
    assert_eq!((its.subject.as_deref(), its.answers, its.changed), (Some("Plans"), true, false));
    assert_eq!(world.records.draft("c2", 7).unwrap(), None);
    for other in [8, 9, 10] {
        assert_eq!(world.records.draft("c1", other).unwrap(), None);
    }
    // Saved twice, it is shown once, at its newest.
    let listed = world.records.changes("2026-11-01", 10).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].id, listed[0].at.as_str()), (one, "2026-11-03T12:00:00+00:00"));
    assert_eq!((listed[0].name.as_str(), &listed[0].made), ("watcher", &Made::Draft(Some(its))));

    world.run("UPDATE drafts SET saved_by='a-composers-own' WHERE id=7");
    assert!(world.records.draft("c1", 7).unwrap().unwrap().changed);
    world.run("UPDATE drafts SET saved_by=NULL WHERE id=7");
    assert!(world.made(one).unwrap().changed);
    // On its way out, its copy still on the server, it counts as gone.
    world.run("INSERT INTO draft_journal (draft_id, version, account, discard, saved_at, due_at) VALUES (7, 4, 'ada@example.test', 1, 0, 0)");
    assert_eq!(world.records.draft("c1", 7).unwrap(), None);
    assert_eq!(world.made(one), None);
    assert_eq!(world.records.numbered(second).unwrap(), None, "a change of its draft's is no change of its own");
}

#[test]
fn a_program_is_held_to_so_many_changes_since_an_hour_ago_and_each_to_its_own() {
    let world = world();
    let new = |program, at| NewChange {
        program,
        name: "watcher",
        kind: DRAFT,
        account: ADA,
        origin: None,
        mark: None,
        moved: None,
        at,
    };
    let begin = |program, at, hour| {
        let begun = world.records.begin(&[new(program, at)], hour, 2, "2026-10-01").unwrap();
        begun.map(|ids| ids[0])
    };
    let one = begin("c1", "2026-11-02T10:00:00+00:00", "2026-11-02T09:00:00+00:00").unwrap();
    let two = begin("c1", "2026-11-02T10:30:00+00:00", "2026-11-02T09:30:00+00:00").unwrap();
    assert!(two > one);
    assert_eq!(begin("c1", "2026-11-02T10:59:00+00:00", "2026-11-02T09:59:00+00:00"), None);
    assert!(begin("c2", "2026-11-02T10:59:00+00:00", "2026-11-02T09:59:00+00:00").is_some());
    assert!(begin("c1", "2026-11-02T11:00:00+00:00", "2026-11-02T10:00:00+00:00").is_some());
    assert_eq!(world.recorded(), 4);

    // One that wasn't made leaves no record, unless its draft is there after all.
    world.records.not_made(one).unwrap();
    assert_eq!(world.recorded(), 3);
    world.draft(7, &key(two), &key(two));
    world.records.not_made(two).unwrap();
    assert_eq!(world.recorded(), 3);
}

#[test]
fn a_change_is_let_go_once_it_is_old_but_for_a_draft_that_is_still_there() {
    let world = world();
    let gone = world.change("c1", DRAFT, None, "2026-10-01");
    world.change("c1", DRAFT_DELETED, Some(gone), "2026-10-02");
    let kept = world.change("c1", DRAFT, None, "2026-10-01");
    world.draft(7, &key(kept), &key(kept));
    let late = world.change("c1", DRAFT, None, "2026-10-01");
    world.run(&format!("UPDATE program_changes SET at='2026-11-02' WHERE id={late}"));
    // Each begins with what is older let go.
    world.change("c1", DRAFT, None, "2026-11-03");
    for (id, there) in [(gone, false), (kept, true), (late, true)] {
        assert_eq!(world.records.numbered(id).unwrap().is_some(), there, "{id}");
    }
    assert_eq!(world.recorded(), 3);
    assert_eq!(world.records.draft("c1", 7).unwrap().unwrap().origin, kept);
    let listed: Vec<i64> = world.records.changes("2026-11-01", 10).unwrap().iter().map(|one| one.id).collect();
    assert_eq!(listed, [late + 1, late]);
    assert_eq!(world.records.changes("2026-11-01", 1).unwrap().len(), 1);
}

fn mark(account: &str, message: i64, read: Option<bool>, starred: Option<bool>) -> Mark {
    Mark { account: account.to_owned(), message, read, starred }
}

/// What the program `c1` asks to be recorded as it marks these at once.
fn of_marks<'a>(marks: &'a [Mark], at: &'a str) -> Vec<NewChange<'a>> {
    let one = |mark: &'a Mark| NewChange {
        program: "c1",
        name: "watcher",
        kind: MARK,
        account: &mark.account,
        origin: None,
        mark: Some(mark),
        moved: None,
        at,
    };
    marks.iter().map(one).collect()
}

impl World {
    /// Record `marks` as one request of the program `c1`, at noon on `day`.
    fn marks(&self, marks: &[Mark], day: &str) -> Vec<i64> {
        let at = format!("{day}T12:00:00+00:00");
        self.records.begin(&of_marks(marks, &at), &format!("{day}T11:00:00+00:00"), 100, "2026-10-15").unwrap().unwrap()
    }
}

#[test]
fn messages_marked_at_once_are_one_change_of_each_account_with_each_message_as_it_is_now() {
    let world = world();
    let its = [
        mark(ADA, 1, Some(true), None),
        mark(BOB, 3, Some(true), Some(false)),
        mark(ADA, 4, Some(true), None),
        mark(ADA, 5, None, Some(true)),
    ];
    let ids = world.marks(&its, "2026-11-02");
    let later = world.change("c1", DRAFT, None, "2026-11-03");
    let listed = world.records.changes("2026-11-01", 10).unwrap();
    let seen: Vec<(i64, &str)> = listed.iter().map(|one| (one.id, one.account.as_str())).collect();
    assert_eq!(seen, [(later, ADA), (ids[0], ADA), (ids[1], BOB)], "the newest first, by the last of each");
    assert_eq!(listed[0].made, Made::Draft(None));
    let held = |read, leaving| Some(Held { read, starred: false, leaving, subject: Some("Quokka".to_owned()) });
    let marked = |at: usize, now| Marked { mark: its[at].clone(), stands: (true, true), now };
    assert_eq!(
        listed[1].made,
        Made::Marks(vec![marked(0, held(true, false)), marked(2, held(false, true)), marked(3, None)])
    );
    assert_eq!(world.records.numbered(ids[1]).unwrap().unwrap().made, Made::Marks(vec![marked(1, held(false, false))]));
    assert_eq!(world.records.numbered(ids[2]).unwrap(), None, "one of many is no change of its own");
    // The Inbox's copy speaks for the message, whatever another says.
    world.run("UPDATE messages SET seen=0, flagged=1 WHERE pk=11");
    assert_eq!(world.records.numbered(ids[0]).unwrap().unwrap().made, listed[1].made);
    // An account gone takes what was marked in it, and no other's.
    world.run("DELETE FROM program_changes WHERE account='bob@example.test'");
    assert_eq!(world.records.changes("2026-11-01", 10).unwrap().len(), 2);
}

#[test]
fn a_mark_undone_or_made_again_by_a_later_change_stands_no_more() {
    let world = world();
    let its = [mark(ADA, 1, Some(true), Some(true)), mark(ADA, 2, Some(true), None)];
    let first = world.marks(&its, "2026-11-02")[0];
    let stands = |id: i64| match world.records.numbered(id).unwrap().unwrap().made {
        Made::Marks(marks) => marks.iter().map(|one| one.stands).collect::<Vec<_>>(),
        made => panic!("{made:?} is no marks"),
    };
    assert_eq!(stands(first), [(true, true), (true, true)]);
    // Bob's message is another, whatever its number says.
    world.marks(&[mark(BOB, 1, Some(true), Some(true))], "2026-11-02");
    let again = world.marks(&[mark(ADA, 1, None, Some(true))], "2026-11-03")[0];
    assert_eq!((stands(first), stands(again)), (vec![(true, false), (true, true)], vec![(true, true)]));
    world.records.undone(first, &[1]).unwrap();
    assert_eq!((stands(first), stands(again)), (vec![(false, false), (true, true)], vec![(true, true)]));
    world.records.undone(first, &[2]).unwrap();
    assert_eq!(stands(first), [(false, false), (false, false)]);
}

#[test]
fn messages_marked_at_once_are_each_counted_and_none_is_recorded_past_the_most() {
    let world = world();
    let its: Vec<Mark> = [1, 2, 4].map(|key| mark(ADA, key, Some(true), None)).to_vec();
    let at = "2026-11-02T12:00:00+00:00";
    let begin = |marks: &[Mark], most| {
        let begun = world.records.begin(&of_marks(marks, at), "2026-11-02T11:00:00+00:00", most, "2026-10-15");
        begun.unwrap().map(|ids| ids.len())
    };
    assert_eq!((begin(&its, 2), world.recorded()), (None, 0));
    assert_eq!((begin(&its, 4), world.recorded()), (Some(3), 3));
    assert_eq!((begin(&its[..2], 4), begin(&its[..1], 4), begin(&its[..1], 4)), (None, Some(1), None));
    assert_eq!((begin(&[], 4), world.recorded()), (Some(0), 4));
}

#[test]
fn marks_are_let_go_once_they_are_old_all_those_of_a_request_together() {
    let world = world();
    let its = [mark(ADA, 1, Some(true), None), mark(ADA, 2, Some(true), None)];
    let old = world.marks(&its, "2026-10-01");
    let kept = world.marks(&its, "2026-10-20");
    world.marks(&its[..1], "2026-11-03");
    assert_eq!(world.recorded(), 3);
    assert_eq!(world.records.numbered(old[0]).unwrap(), None);
    assert!(world.records.numbered(kept[0]).unwrap().is_some());
}

fn moving(account: &str, message: i64) -> Move {
    let message_id = format!("<{message}@x>");
    Move { account: account.to_owned(), message, message_id, from: "INBOX".to_owned() }
}

impl World {
    /// Record `moves` as one request of the program `c1`, to the folder `to`.
    fn moves(&self, moves: &[Move], to: Option<&str>) -> Vec<i64> {
        let mut new = Vec::new();
        for one in moves {
            new.push(NewChange {
                program: "c1",
                name: "watcher",
                kind: MOVE,
                account: &one.account,
                origin: None,
                mark: None,
                moved: Some((one, to)),
                at: "2026-11-02T12:00:00+00:00",
            });
        }
        self.records.begin(&new, "2026-11-02T11:00:00+00:00", 100, "2026-10-15").unwrap().unwrap()
    }

    /// The command of the move `one`, as the mailbox keeps it under `request`.
    fn command(&self, id: i64, kind: &str, one: &Move, request: &str, state: &str) {
        let key = idempotency_key(kind, &one.account, &one.message_id, 0, request);
        self.run(&format!(
            "INSERT INTO mail_commands (id, account, idempotency_key, kind, message_id, src_folder, params, state, \
             created_at) VALUES ({id}, '{}', '{key}', '{kind}', '{}', 'INBOX', '{{\"subject\": \"As it went\"}}', \
             '{state}', 'now')",
            one.account, one.message_id
        ));
    }

    /// The folder the messages of the change numbered `id` went to, and the command each can be taken back by.
    fn filed(&self, id: i64) -> (Option<String>, Vec<Option<i64>>) {
        match self.records.numbered(id).unwrap().unwrap().made {
            Made::Moves { to, each } => (to, each.iter().map(|one| one.command).collect()),
            made => panic!("{made:?} is no moves"),
        }
    }
}

#[test]
fn every_copy_of_a_message_is_told_the_one_to_show_first() {
    let world = world();
    let folders = |accounts: &[&str], key| -> Vec<String> {
        world.database.copies(&of(accounts), key).unwrap().into_iter().map(|one| one.folder).collect()
    };
    assert_eq!(folders(&[ADA], 1), ["INBOX", "All Mail"]);
    world.run("UPDATE messages SET pending_removal=7 WHERE pk=10");
    assert_eq!(folders(&[ADA], 1), ["All Mail", "INBOX"]);
    assert!(folders(&[ADA], 3).is_empty() && folders(&[], 1).is_empty() && folders(&[ADA], 5).is_empty());
}

#[test]
fn messages_filed_at_once_are_one_change_of_each_account_each_found_by_the_command_that_moved_it() {
    let world = world();
    let its = [moving(ADA, 1), moving(BOB, 3), moving(ADA, 5)];
    let ids = world.moves(&its, None);
    for (at, one) in its.iter().enumerate() {
        world.command(20 + i64::try_from(at).unwrap(), "archive", one, &key(ids[at]), "queued");
    }
    let listed = world.records.changes("2026-11-01", 10).unwrap();
    assert_eq!(listed.iter().map(|one| one.id).collect::<Vec<_>>(), [ids[0], ids[1]]);
    let moved = |message, command, subject: &str| Moved { message, command, subject: Some(subject.to_owned()) };
    let each = vec![moved(1, Some(20), "Quokka"), moved(5, Some(22), "As it went")];
    assert_eq!(listed[0].made, Made::Moves { to: None, each }, "one gone from here is still told by its subject");

    // To a folder is another kind of command, and its name as the person reads it is kept.
    let to = world.moves(&its[..1], Some("Receipts"));
    world.command(30, "move", &its[0], &key(to[0]), "done");
    assert_eq!(world.filed(to[0]), (Some("Receipts".to_owned()), vec![Some(30)]));
}

#[test]
fn a_move_can_be_taken_back_until_it_is_undone_or_refused_or_the_message_is_moved_again() {
    let world = world();
    let one = moving(ADA, 1);
    let id = world.moves(std::slice::from_ref(&one), None)[0];
    assert_eq!(world.filed(id).1, [None], "nothing moved it");
    world.command(20, "archive", &one, &key(id), "queued");
    for (sql, then) in [
        ("UPDATE mail_commands SET state='done'", Some(20)),
        ("UPDATE mail_commands SET state='error'", None),
        ("UPDATE mail_commands SET state='done', params=json_set(params, '$.undone', 1)", None),
        ("UPDATE mail_commands SET params='{}'", Some(20)),
    ] {
        world.run(sql);
        assert_eq!(world.filed(id).1, [then], "{sql}");
    }
    // A flag is no move, nor is one that was refused or undone, or another message's.
    world.command(21, "flag", &one, "a", "done");
    world.command(22, "move", &moving(ADA, 2), "b", "done");
    world.command(23, "move", &one, "c", "error");
    assert_eq!(world.filed(id).1, [Some(20)]);
    world.run("UPDATE mail_commands SET state='done' WHERE id=23");
    assert_eq!(world.filed(id).1, [None]);
    world.run("UPDATE mail_commands SET params=json_set(params, '$.undone', 1) WHERE id=23");
    assert_eq!(world.filed(id).1, [Some(20)], "back where the program put it");
}

#[test]
fn a_move_that_was_not_made_leaves_those_of_its_request_listed() {
    let world = world();
    let its = [moving(ADA, 1), moving(ADA, 2), moving(ADA, 4)];
    let ids = world.moves(&its, None);
    world.command(20, "archive", &its[1], &key(ids[1]), "queued");
    world.records.not_made(ids[0]).unwrap();
    assert_eq!(world.records.numbered(ids[0]).unwrap(), None);
    assert_eq!(world.filed(ids[1]).1, [Some(20), None]);
    world.records.not_made(ids[1]).unwrap();
    assert_eq!(world.recorded(), 2, "one that was made after all stays");
    world.records.not_made(ids[2]).unwrap();
    assert_eq!((world.recorded(), world.filed(ids[1]).1), (1, vec![Some(20)]));
}
