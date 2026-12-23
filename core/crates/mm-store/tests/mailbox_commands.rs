//! The change queue's commands and Undo's stack as the store keeps them: a request seen again finds its row, a claim
//! is had once, a failed block leaves nothing behind, and the stack keeps its newest.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::seams::{Outside, Tripped};
use mm_mailbox::command_ports::{self, NewCommand};
use mm_store::{Database, DbKey, Store};
use serde_json::json;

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

/// The two tables, as the newest schema golden has them.
const TABLES: &str = "
CREATE TABLE mail_commands(id INTEGER PRIMARY KEY AUTOINCREMENT, account TEXT NOT NULL,
  idempotency_key TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, message_id TEXT, src_folder TEXT NOT NULL, dest TEXT,
  params TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'queued', attempts INTEGER NOT NULL DEFAULT 0,
  next_attempt_at INTEGER NOT NULL DEFAULT 0, applied INTEGER NOT NULL DEFAULT 0, begun INTEGER NOT NULL DEFAULT 0,
  outcome TEXT, last_error TEXT, created_at TEXT NOT NULL, done_at TEXT, silent_until INTEGER NOT NULL DEFAULT 0);
CREATE TABLE undo_entries (id INTEGER PRIMARY KEY AUTOINCREMENT, grp TEXT, entry TEXT NOT NULL,
  created_at TEXT NOT NULL);
CREATE TABLE sync_state (account TEXT NOT NULL, folder TEXT NOT NULL DEFAULT 'INBOX', uidvalidity INTEGER,
  PRIMARY KEY(account, folder));
";

fn database(dir: &Path) -> Database {
    let key = DbKey::from_bytes([0x5e; 32]);
    let path = dir.join("mailmind.db");
    Store::open(&path, &key).unwrap().create_list_tables().unwrap();
    let database = Database::new(path, key, Arc::new(Open));
    database.read(|c| c.execute_batch(TABLES)).unwrap();
    database
}

fn new<'a>(key: &'a str, params: &'a serde_json::Value) -> NewCommand<'a> {
    NewCommand {
        account: "ada@example.test",
        idempotency_key: key,
        kind: "trash",
        message_id: "<m@example.test>",
        src_folder: "INBOX",
        dest: Some("Trash"),
        params,
        created_at: "2026-11-02T12:00:00+00:00",
    }
}

/// The changes due at `now`, where a server that said nothing is left alone for a minute.
fn due(store: &Database, now: i64) -> Vec<i64> {
    command_ports::read(store, |tx| tx.due(now, 60)).unwrap().into_iter().map(|(id, _)| id).collect()
}

#[test]
fn a_request_seen_before_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({"uid": 5});
    let first = command_ports::write(&store, |tx| tx.insert_command(&new("trash:a:m:r1", &params))).unwrap();
    assert_eq!(command_ports::write(&store, |tx| tx.insert_command(&new("trash:a:m:r1", &params))).unwrap(), None);
    let row = command_ports::read(&store, |tx| tx.command(first.unwrap())).unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.params, row.dest.as_deref()), ("queued", params, Some("Trash")));
    assert_eq!(due(&store, 0).len(), 1);
}

#[test]
fn a_claim_is_had_once_and_a_put_back_is_due_when_it_says() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let ids: Vec<i64> = ["r1", "r2"]
        .iter()
        .map(|r| {
            let of_its_own = NewCommand { message_id: r, ..new(r, &params) };
            command_ports::write(&store, |tx| tx.insert_command(&of_its_own)).unwrap().unwrap()
        })
        .collect();
    assert_eq!(due(&store, 0), ids);
    let claimed = command_ports::write(&store, |tx| tx.claim(ids[0])).unwrap();
    assert_eq!(claimed.map(|c| c.state), Some("running".to_owned()));
    assert_eq!(command_ports::write(&store, |tx| tx.claim(ids[0])).unwrap(), None);
    assert_eq!(due(&store, 0), [ids[1]]);

    command_ports::write(&store, |tx| tx.put_back(ids[0], 100)).unwrap();
    assert_eq!(due(&store, 99), [ids[1]]);
    assert_eq!(due(&store, 100), ids);
    assert_eq!(command_ports::read(&store, |tx| tx.next_due(0)).unwrap(), Some(100));
}

/// A process that ended in the middle of its tries, as the next one starts: the server of one that had begun may be at
/// it still, and is left alone until it can't be.
#[test]
fn what_a_crash_left_running_is_due_at_once_but_what_had_begun() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let ids = command_ports::write(&store, |tx| {
        let ids = ["r1", "r2"].map(|r| tx.insert_command(&NewCommand { message_id: r, ..new(r, &params) }));
        let ids: Vec<i64> = ids.into_iter().filter_map(Result::transpose).collect::<Result<_, _>>()?;
        for id in &ids {
            tx.claim(*id)?;
        }
        tx.set_begun(ids[1])?;
        Ok(ids)
    })
    .unwrap();
    assert_eq!(due(&store, 100), Vec::<i64>::new());
    command_ports::write(&store, |tx| tx.reset_running(160)).unwrap();
    assert_eq!((due(&store, 100), due(&store, 160)), (vec![ids[0]], ids));
}

#[test]
fn a_row_given_up_on_is_asked_again_and_only_one_not_applied_is_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let id = command_ports::write(&store, |tx| tx.insert_command(&new("r1", &params))).unwrap().unwrap();
    command_ports::write(&store, |tx| tx.attempt_failed(id, true, 101, 0, "refused")).unwrap();
    let given_up = command_ports::read(&store, |tx| tx.command(id)).unwrap().unwrap();
    assert_eq!(
        (given_up.state.as_str(), given_up.attempts, given_up.last_error.as_deref()),
        ("error", 101, Some("refused"))
    );
    assert_eq!(command_ports::read(&store, |tx| tx.open_counts()).unwrap().get("error"), Some(&1));

    assert!(command_ports::write(&store, |tx| tx.requeue(id)).unwrap());
    assert!(!command_ports::write(&store, |tx| tx.requeue(id)).unwrap(), "only a row given up on goes back");
    let asked = command_ports::read(&store, |tx| tx.command(id)).unwrap().unwrap();
    assert_eq!((asked.state.as_str(), asked.attempts, asked.last_error), ("queued", 0, None));

    command_ports::write(&store, |tx| tx.mark_applied(id)).unwrap();
    assert!(!command_ports::write(&store, |tx| tx.cancel_unapplied(id)).unwrap());
    command_ports::write(&store, |tx| tx.finish(id, "2026-11-02T12:01:00+00:00")).unwrap();
    assert_eq!(command_ports::read(&store, |tx| tx.command(id)).unwrap().unwrap().state, "done");

    let other = command_ports::write(&store, |tx| tx.insert_command(&new("r2", &params))).unwrap().unwrap();
    assert!(command_ports::write(&store, |tx| tx.cancel_unapplied(other)).unwrap());
    assert_eq!(command_ports::read(&store, |tx| tx.command(other)).unwrap(), None);
}

#[test]
fn a_block_that_fails_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let failed: Result<(), Fault> = command_ports::write(&store, |tx| {
        tx.insert_command(&new("r1", &params))?;
        Err(Fault::new("Boom"))
    });
    assert_eq!(failed, Err(Fault::new("Boom")));
    assert_eq!(due(&store, 0), Vec::<i64>::new());
}

#[test]
fn an_accounts_changes_backing_off_come_due_at_once_and_no_others() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let insert = |key: &str, account: &'static str| {
        let row = NewCommand { account, ..new(key, &params) };
        command_ports::write(&store, |tx| tx.insert_command(&row)).unwrap().unwrap()
    };
    let (waiting, given_up, running, ready, bea) = (
        insert("r1", "ada@example.test"),
        insert("r2", "ada@example.test"),
        insert("r3", "ada@example.test"),
        insert("r4", "ada@example.test"),
        insert("r5", "bea@example.test"),
    );
    command_ports::write(&store, |tx| {
        tx.attempt_failed(waiting, false, 3, 500, "ConnectionRefused")?;
        tx.attempt_failed(given_up, true, 101, 0, "refused")?;
        tx.claim(running)?;
        tx.attempt_failed(ready, false, 1, 90, "ConnectionRefused")?;
        tx.attempt_failed(bea, false, 2, 500, "ConnectionRefused")
    })
    .unwrap();

    let released = command_ports::write(&store, |tx| tx.release("ada@example.test", 100)).unwrap();
    assert_eq!(released, 1, "only the one still waiting");
    assert_eq!(due(&store, 100), [waiting, ready]);
    let row = command_ports::read(&store, |tx| tx.command(waiting)).unwrap().unwrap();
    assert_eq!((row.attempts, row.next_attempt_at), (3, 100), "its attempts stand");
    let state = |id| command_ports::read(&store, |tx| tx.command(id)).unwrap().unwrap().state;
    assert_eq!((state(given_up), state(running)), ("error".to_owned(), "running".to_owned()));
    assert_eq!(command_ports::read(&store, |tx| tx.next_due(100)).unwrap(), Some(500), "Bea's still waits");
}

/// Each change is due when it says, whatever becomes of the others: but for a mark of a copy whose move has begun,
/// which waits until that move is over, as no one knows where the copy is meanwhile.
#[test]
fn a_mark_waits_for_a_move_of_its_copy_that_has_begun_and_no_change_for_any_other() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let (five, six) = (json!({"uid": 5}), json!({"uid": 6}));
    let insert = |key: &str, kind: &'static str, params| {
        let row = NewCommand { kind, ..new(key, params) };
        command_ports::write(&store, |tx| tx.insert_command(&row)).unwrap().unwrap()
    };
    let moved = insert("a", "trash", &five);
    let (its_mark, anothers) = (insert("b", "flag", &five), insert("c", "flag", &six));
    command_ports::write(&store, |tx| tx.attempt_failed(moved, false, 1, 500, "ConnectionRefused")).unwrap();
    assert_eq!(due(&store, 499), [its_mark, anothers], "no try has reached the server: it is where it was");
    command_ports::write(&store, |tx| tx.set_begun(moved)).unwrap();
    assert_eq!(due(&store, 499), [anothers]);
    assert_eq!(due(&store, 500), [moved, anothers]);
    for over in [true, false] {
        if over {
            command_ports::write(&store, |tx| tx.attempt_failed(moved, true, 101, 0, "refused")).unwrap();
        } else {
            command_ports::write(&store, |tx| tx.requeue(moved)).unwrap();
            command_ports::write(&store, |tx| tx.mark_applied(moved).and_then(|()| tx.finish(moved, ""))).unwrap();
        }
        assert_eq!(due(&store, 500), [its_mark, anothers], "{over}");
    }
}

/// A silence counts only where a try may have reached the server, and only for as long as one lasts, though the clock
/// was set back since. A server that answers again leaves it be.
#[test]
fn a_change_its_server_may_be_at_still_is_not_due_until_it_cant_be() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let params = json!({});
    let id = command_ports::write(&store, |tx| tx.insert_command(&new("r1", &params))).unwrap().unwrap();
    command_ports::write(&store, |tx| tx.set_silent(id, 900)).unwrap();
    assert_eq!(due(&store, 850), [id], "no try had reached it");
    command_ports::write(&store, |tx| {
        tx.set_begun(id)?;
        tx.set_silent(id, 900)?;
        tx.release("ada@example.test", 850)
    })
    .unwrap();
    assert_eq!((due(&store, 840), due(&store, 899)), (vec![], vec![]));
    assert_eq!(command_ports::read(&store, |tx| tx.next_due(850)).unwrap(), Some(900));
    assert_eq!((due(&store, 900), due(&store, 839)), (vec![id], vec![id]));
}

#[test]
fn the_undo_stack_keeps_its_newest_and_finds_a_group() {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    let at = |hour: u32| format!("2026-11-02T{hour:02}:00:00+00:00");
    command_ports::write(&store, |tx| {
        for (n, group) in ["a", "b", "c"].iter().enumerate() {
            tx.undo_insert(group, &json!({"n": n}), &at(u32::try_from(n).unwrap()))?;
        }
        Ok(())
    })
    .unwrap();
    let groups = || -> Vec<String> {
        let rows = command_ports::read(&store, |tx| tx.undo_rows()).unwrap();
        rows.into_iter().map(|row| row.group.unwrap()).collect()
    };
    assert_eq!(groups(), ["c", "b", "a"]);
    assert_eq!(command_ports::read(&store, |tx| tx.undo_top()).unwrap().unwrap().entry, json!({"n": 2}));
    let b = command_ports::read(&store, |tx| tx.undo_group_row("b")).unwrap().unwrap();
    assert_eq!((b.group.as_deref(), &b.entry, b.at.as_str()), (Some("b"), &json!({"n": 1}), at(1).as_str()));

    // One taken off goes back where it stood.
    command_ports::write(&store, |tx| tx.undo_delete(b.id)).unwrap();
    assert_eq!(groups(), ["c", "a"]);
    command_ports::write(&store, |tx| tx.undo_restore(&b)).unwrap();
    assert_eq!(command_ports::read(&store, |tx| tx.undo_group_row("b")).unwrap(), Some(b.clone()));
    assert_eq!(groups(), ["c", "b", "a"]);

    command_ports::write(&store, |tx| tx.undo_update(b.id, &json!({"children": [1]}))).unwrap();
    let entries = command_ports::read(&store, |tx| tx.undo_entries(&at(1))).unwrap();
    assert_eq!(entries, [json!({"children": [1]}), json!({"n": 2})]);

    command_ports::write(&store, |tx| tx.undo_keep(2)).unwrap();
    assert_eq!(groups(), ["c", "b"]);
    command_ports::write(&store, |tx| tx.undo_expire(&at(2))).unwrap();
    assert_eq!(groups(), ["c"]);
}

/// Each message's folder, date and subject, all under one identity.
fn shown_elsewhere(mail: &[(&str, i64, &str)]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let store = database(dir.path());
    store
        .write(|c| {
            c.execute(
                "INSERT INTO message_identity (key, account, identity) VALUES (1, 'ada@example.test', 'one')",
                [],
            )?;
            for (n, (folder, ts, subject)) in mail.iter().enumerate() {
                c.execute(
                    "INSERT INTO messages (pk, account, kind, folder, uid, message_id, from_addr, subject, ts, \
                     message_key) \
                     VALUES (?1, 'ada@example.test', 'gmail', ?2, ?1, '<one>', 'pat@example.test', ?3, ?4, 1)",
                    rusqlite::params![i64::try_from(n).unwrap() + 1, folder, subject, ts],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let rows = command_ports::read(&store, |tx| tx.shown_elsewhere(1)).unwrap();
    rows.into_iter().map(|(_, folder)| folder).collect()
}

/// Two mails may have one Message-ID, a list's copy or a forged one beside one's own.
#[test]
fn a_message_is_shown_elsewhere_where_it_is_the_same_and_no_folder_holds_two() {
    let same = |folder| (folder, 100, "Lunch");
    assert_eq!(shown_elsewhere(&[same("INBOX"), same("Clients"), same("All")]), ["Clients", "All"]);
    assert_eq!(shown_elsewhere(&[same("INBOX"), ("Clients", 100, "[list] Lunch"), ("All", 200, "Lunch")]).len(), 0);
    assert_eq!(shown_elsewhere(&[same("INBOX"), same("Clients"), same("All"), same("All")]).len(), 0);
}
