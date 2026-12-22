//! The change queue's tries, as its worker and a click make them, when one panics: it is an attempt that failed
//! (`Panic`), so its row never stays claimed until a restart with its message hidden; it is tried again after its
//! back-off, its message is listed again at its last attempt, and the rest of the pass still applies. And a try a
//! person was answered before (`submit_after_answer`): it waits behind what a person waits for on the gate, leaving
//! the gate first to what they ask next, and one that won't happen goes to the tray, told, as the worker's does. And
//! the wait a change is left that its server went silent on, which a later change of its message goes behind. A world
//! of stand-ins; every address is fictional.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_kernel::MessageCopy;
use mm_kernel::errors::{Fault, PANIC, READ_ONLY};
use mm_kernel::seams::{Clock, Moment};
use mm_mailbox::command::{Accepted, Command, Message, Outcome};
use mm_mailbox::command_ports::{CommandStore, MoveAccount, MoveAccounts, NewCommand, Tokens, Tx, UndoRow, write};
use mm_mailbox::commands::{CommandParts, MailCommands};
use mm_mailbox::destination::Provider;
use mm_mailbox::gates::{Gates, Priority, Refused, Wait};
use mm_mailbox::server_ops::ServerOps;
use mm_mailbox::session::{MailServer, MailServers, ServerError};
use mm_mailbox::sync_ports::{Events, MailboxEvent};
use mm_mailbox::workers::Queue;
use serde_json::{Value, json};

/// An account whose change panics as it is tried, as a malformed answer could make it.
const PANICS: &str = "panics@example.test";
const ADA: &str = "ada@example.test";
/// An account removed since its change was accepted.
const GONE: &str = "gone@example.test";
/// An account whose server says nothing.
const SILENT: &str = "silent@example.test";
/// An account whose server says NO to everything.
const REFUSES: &str = "refuses@example.test";
const NOW: i64 = 1_793_620_800;

#[derive(Debug, Default)]
struct World {
    rows: Mutex<Vec<Command>>,
    /// The messages each change hid from the lists, by its id.
    hidden: Mutex<BTreeMap<i64, Vec<i64>>>,
    /// The changes whose messages were listed again.
    listed_again: Mutex<Vec<i64>>,
    /// The messages a change that applied took out of the store.
    deleted: Mutex<Vec<i64>>,
    said: Mutex<Vec<MailboxEvent>>,
    /// The priority of each job run on a gate, in order.
    gated: Mutex<Vec<Priority>>,
    /// How long each job run on a gate left it to others first.
    yielded: Mutex<Vec<Duration>>,
    /// How many times a server was asked.
    asked: Mutex<usize>,
    /// A job that waits for the gate, which takes it as the one before it ends, before that one's caller goes on.
    next: Mutex<Option<Next>>,
    /// The clock, in seconds.
    now: AtomicI64,
}

struct Next(Box<dyn FnOnce() + Send>);

impl std::fmt::Debug for Next {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Next")
    }
}

impl World {
    fn new() -> Arc<World> {
        Arc::new(World { now: AtomicI64::new(NOW), ..World::default() })
    }

    /// A change to Trash, its message `pk` hidden from the lists as it was accepted. One `applied` has reached its
    /// server already and has only its bookkeeping left.
    fn trash(&self, id: i64, account: &str, pk: i64, applied: bool, attempts: i64) {
        self.rows.lock().unwrap().push(Command {
            id,
            account: account.to_owned(),
            kind: "trash".to_owned(),
            message_id: format!("<{id}@example.test>"),
            src_folder: "INBOX".to_owned(),
            dest: None,
            params: json!({}),
            state: "queued".to_owned(),
            attempts,
            next_attempt_at: 0,
            silent_until: 0,
            applied,
            begun: applied,
            outcome: json!({}),
            last_error: None,
            created_at: "2026-11-16T09:00:00Z".to_owned(),
        });
        self.hidden.lock().unwrap().insert(id, vec![pk]);
    }

    fn row(&self, id: i64) -> Command {
        self.rows.lock().unwrap().iter().find(|r| r.id == id).unwrap().clone()
    }

    fn change(&self, id: i64, change: impl FnOnce(&mut Command)) {
        if let Some(row) = self.rows.lock().unwrap().iter_mut().find(|r| r.id == id) {
            change(row);
        }
    }

    fn said(&self) -> Vec<MailboxEvent> {
        std::mem::take(&mut *self.said.lock().unwrap())
    }
}

impl CommandStore for World {
    fn write(&self, work: &mut dyn FnMut(&dyn Tx) -> Result<(), Fault>) -> Result<(), Fault> {
        work(self)
    }

    fn read(&self, work: &mut dyn FnMut(&dyn Tx) -> Result<(), Fault>) -> Result<(), Fault> {
        work(self)
    }
}

/// Only what the worker's try and a click's ask of a block of work.
impl Tx for World {
    fn command(&self, id: i64) -> Result<Option<Command>, Fault> {
        Ok(self.rows.lock().unwrap().iter().find(|r| r.id == id).cloned())
    }

    fn due(&self, now: i64) -> Result<Vec<i64>, Fault> {
        let rows = self.rows.lock().unwrap();
        let waits = |r: &Command| r.next_attempt_at.max(r.silent_until) > now;
        let behind = |r: &Command| {
            rows.iter().any(|b| b.id < r.id && b.message_id == r.message_id && b.state != "done" && waits(b))
        };
        Ok(rows.iter().filter(|r| r.state == "queued" && !waits(r) && !behind(r)).map(|r| r.id).collect())
    }

    fn claim(&self, id: i64) -> Result<Option<Command>, Fault> {
        let mut rows = self.rows.lock().unwrap();
        let Some(row) = rows.iter_mut().find(|r| r.id == id && r.state == "queued") else { return Ok(None) };
        "running".clone_into(&mut row.state);
        Ok(Some(row.clone()))
    }

    fn put_back(&self, id: i64, due: i64) -> Result<(), Fault> {
        self.change(id, |r| {
            if r.state == "running" {
                "queued".clone_into(&mut r.state);
                r.next_attempt_at = due;
            }
        });
        Ok(())
    }

    fn attempt_failed(&self, id: i64, terminal: bool, attempts: i64, due: i64, error: &str) -> Result<(), Fault> {
        self.change(id, |r| {
            r.state = if terminal { "error" } else { "queued" }.to_owned();
            (r.attempts, r.next_attempt_at, r.last_error) = (attempts, due, Some(error.to_owned()));
        });
        Ok(())
    }

    fn restore_pending(&self, command: i64) -> Result<usize, Fault> {
        let listed = self.hidden.lock().unwrap().remove(&command).map_or(0, |pks| pks.len());
        self.listed_again.lock().unwrap().push(command);
        Ok(listed)
    }

    fn pending_removal_pks(&self, command: i64) -> Result<Vec<i64>, Fault> {
        Ok(self.hidden.lock().unwrap().get(&command).cloned().unwrap_or_default())
    }

    fn delete_message(&self, pk: i64, _now: i64) -> Result<(), Fault> {
        self.deleted.lock().unwrap().push(pk);
        Ok(())
    }

    fn relocate(&self, _pk: i64, _folder: &str, _uid: i64) -> Result<bool, Fault> {
        Ok(false)
    }

    fn mark_applied(&self, id: i64) -> Result<(), Fault> {
        self.change(id, |r| r.applied = true);
        Ok(())
    }

    fn record(&self, _id: i64, _dest: Option<&str>, _outcome: Option<&Value>) -> Result<(), Fault> {
        Ok(())
    }

    fn finish(&self, id: i64, _at: &str) -> Result<(), Fault> {
        self.change(id, |r| {
            "done".clone_into(&mut r.state);
            r.last_error = None;
        });
        Ok(())
    }

    fn message(&self, _pk: i64) -> Result<Option<Message>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn message_by_msgid(&self, _account: &str, _message_id: &str) -> Result<Option<Message>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn newest_copy_in(&self, _account: &str, _folder: &str, _message_id: &str) -> Result<Option<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn copy_in(&self, _account: &str, _folder: &str, _message_id: &str, _listed: bool) -> Result<bool, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn thread_pks_in(&self, _account: &str, _folder: &str, _thread_id: &str) -> Result<Vec<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn copy_pk(&self, _key: i64, _folder: &str, _uid: Option<i64>) -> Result<Option<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn names_of(&self, _pks: &[i64]) -> Result<BTreeMap<i64, MessageCopy>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn set_local_flags(&self, _pk: i64, _flags: &[(String, bool)]) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn mark_pending_removal(&self, _pk: i64, _command: i64) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn uidvalidity(&self, _account: &str, _folder: &str) -> Result<Option<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn insert_command(&self, _new: &NewCommand<'_>) -> Result<(Option<i64>, bool), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn on_their_way_with(&self, row: &Command) -> Result<Vec<Command>, Fault> {
        let rows = self.rows.lock().unwrap();
        let on_its_way = |r: &&Command| {
            r.id != row.id && r.message_id == row.message_id && !r.applied && ["queued", "running"].contains(&&*r.state)
        };
        Ok(rows.iter().filter(on_its_way).cloned().collect())
    }

    fn latest_move(&self, _account: &str, _message_id: &str) -> Result<Option<Command>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn set_begun(&self, _id: i64) -> Result<(), Fault> {
        unreachable!("no try here opens a session")
    }

    fn set_silent(&self, id: i64, until: i64) -> Result<(), Fault> {
        self.change(id, |r| {
            if r.begun {
                r.silent_until = until;
            }
        });
        Ok(())
    }

    fn aim(&self, _id: i64, _folder: &str, _params: &Value) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn set_params(&self, _id: i64, _params: &Value) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn mark_reversed(&self, _id: i64) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn open_commands(&self, _limit: i64) -> Result<Vec<Command>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn open_counts(&self) -> Result<BTreeMap<String, i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn reset_running(&self) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn requeue(&self, _id: i64) -> Result<bool, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn cancel_unapplied(&self, id: i64) -> Result<bool, Fault> {
        self.rows.lock().unwrap().retain(|r| r.id != id);
        Ok(true)
    }

    fn next_due(&self, _after: i64) -> Result<Option<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn release(&self, account: &str, now: i64) -> Result<usize, Fault> {
        let mut rows = self.rows.lock().unwrap();
        let waiting =
            rows.iter_mut().filter(|r| r.account == account && r.state == "queued" && r.next_attempt_at > now);
        Ok(waiting.map(|r| r.next_attempt_at = now).count())
    }

    fn counts(&self) -> Result<BTreeMap<String, i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_expire(&self, _oldest_kept: &str) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_rows(&self) -> Result<Vec<UndoRow>, Fault> {
        // A try after its answer forgets an undo entry it won't apply; these tests push none.
        Ok(Vec::new())
    }

    fn undo_group_row(&self, _group: &str) -> Result<Option<UndoRow>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_insert(&self, _group: Option<&str>, _entry: &Value, _at: &str) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_update(&self, _id: i64, _entry: &Value) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_delete(&self, _id: i64) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_keep(&self, _keep: i64) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn undo_entries(&self, _oldest_kept: &str) -> Result<Vec<Value>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn record_sync_result(&self, _account: &str, _failed: Option<(&str, &str)>, _when: &str) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn clear_sync_error(&self, _account: &str) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn synced_folders(&self, _account: &str) -> Result<Vec<String>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn stored_uids(&self, _account: &str, _folder: &str) -> Result<Vec<i64>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn prune(
        &self,
        _account: &str,
        _folder: &str,
        _live: &[u32],
        _among: &[i64],
        _when: &str,
        _now: i64,
    ) -> Result<usize, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn audit(&self, _trail: &str, _records: &[Value]) -> Result<(), Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn queued_for_folder(&self, _account: &str, _folder: &str) -> Result<Vec<Command>, Fault> {
        unreachable!("the worker's try never asks it")
    }

    fn forget_folder(&self, _account: &str, _folder: &str, _now: i64) -> Result<usize, Fault> {
        unreachable!("the worker's try never asks it")
    }
}

impl MoveAccounts for World {
    fn move_account(&self, email: &str) -> Result<Option<MoveAccount>, Fault> {
        assert_ne!(email, PANICS, "a panic whose words could quote mail");
        if [SILENT, REFUSES].contains(&email) {
            let (email, trash) = (email.to_owned(), "Trash".to_owned());
            return Ok(Some(MoveAccount { email, trash, provider: Provider::default() }));
        }
        assert_eq!(email, GONE, "only a change that has reached its server, or whose account is gone, is tried here");
        Ok(None)
    }

    fn emails(&self) -> Result<Vec<String>, Fault> {
        Ok(vec![PANICS.to_owned(), ADA.to_owned()])
    }
}

impl MailServers for World {
    fn open(&self, account: &str, _timeout_seconds: u64) -> Result<Box<dyn MailServer>, ServerError> {
        *self.asked.lock().unwrap() += 1;
        match account {
            SILENT => Err(ServerError::Unreachable("Timeout")),
            REFUSES => Err(ServerError::Refused("NO")),
            _ => unreachable!("no other change here reaches a server"),
        }
    }
}

/// Every account's gate, always free.
impl Gates for World {
    fn run(&self, _account: &str, priority: Priority, _wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        self.gated.lock().unwrap().push(priority);
        job();
        let next = self.next.lock().unwrap().take();
        if let Some(Next(next)) = next {
            next();
        }
        Ok(())
    }

    fn run_yielding(
        &self,
        account: &str,
        priority: Priority,
        wait: Wait,
        first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.yielded.lock().unwrap().push(first);
        self.run(account, priority, wait, job)
    }

    fn held(&self, _account: &str) -> bool {
        false
    }
}

impl Clock for World {
    fn now(&self) -> Moment {
        Moment::from_micros(self.now.load(Ordering::SeqCst) * 1_000_000)
    }
}

impl Events for World {
    fn publish(&self, event: MailboxEvent) {
        self.said.lock().unwrap().push(event);
    }
}

impl Tokens for World {
    fn hex(&self, bytes: usize) -> String {
        "0".repeat(bytes * 2)
    }
}

fn commands(world: &Arc<World>) -> MailCommands {
    commands_of(world, false)
}

fn commands_of(world: &Arc<World>, read_only: bool) -> MailCommands {
    MailCommands::new(CommandParts {
        store: world.clone(),
        accounts: world.clone(),
        server: ServerOps::new(world.clone(), read_only),
        gates: world.clone(),
        clock: world.clone(),
        events: world.clone(),
        tokens: world.clone(),
        read_only,
    })
}

#[test]
fn a_read_only_process_refuses_a_change_before_anything_is_written_and_leaves_what_a_full_run_queued() {
    let world = World::new();
    world.trash(1, ADA, 10, false, 0);
    let commands = commands_of(&world, true);
    assert_eq!(commands.accept_move("archive", 20).err(), Some(READ_ONLY));
    let marked = write(&*world, |tx| commands.accept_flags_within(tx, 20, &[("seen", true)]));
    assert_eq!(marked.err(), Some(READ_ONLY));
    assert_eq!(commands.queue_flags(&[(20, vec![("seen", true)])]).err(), Some(READ_ONLY));
    assert_eq!(commands.queue_moves("archive", &[(20, "INBOX", "a")], None).err(), Some(READ_ONLY));
    assert_eq!(commands.retry(1).err(), Some(READ_ONLY), "nor does the tray's Retry ask again");
    commands.drain().unwrap();
    assert_eq!(world.rows.lock().unwrap().len(), 1, "nothing was queued");
    assert_eq!((world.row(1).state.as_str(), world.row(1).attempts), ("queued", 0), "it waits for a full run");
    assert_eq!(world.hidden.lock().unwrap().get(&1), Some(&vec![10]));
    assert_eq!(world.said(), []);
}

#[test]
fn a_try_that_panics_is_an_attempt_that_failed_and_the_next_row_still_applies() {
    let world = World::new();
    world.trash(1, PANICS, 10, false, 0);
    world.trash(2, ADA, 20, true, 0);
    let commands = commands(&world);
    commands.drain().unwrap();
    let panicked = world.row(1);
    assert_eq!(
        (panicked.state.as_str(), panicked.attempts, panicked.last_error.as_deref()),
        ("queued", 1, Some("Panic"))
    );
    assert_eq!(panicked.next_attempt_at, NOW + 20, "it backs off as a lost connection does");
    assert_eq!(world.hidden.lock().unwrap().get(&1), Some(&vec![10]), "its message waits hidden for the next try");
    assert_eq!(world.row(2).state, "done");
    assert_eq!(*world.deleted.lock().unwrap(), [20]);
    assert_eq!(world.said(), [MailboxEvent::Applied { id: 2, account: ADA.to_owned() }]);

    // Its claim was let go: the pass after its back-off tries it again.
    world.now.fetch_add(20, Ordering::SeqCst);
    commands.drain().unwrap();
    assert_eq!(world.row(1).attempts, 2);
}

#[test]
fn a_server_that_answers_again_lets_its_changes_go_at_once_their_attempts_counted() {
    let world = World::new();
    world.trash(1, PANICS, 10, false, 0);
    let commands = commands(&world);
    commands.drain().unwrap();
    assert_eq!(world.row(1).next_attempt_at, NOW + 20, "it backs off");
    assert_eq!(commands.release(ADA).unwrap(), 0, "another account's server lets nothing of it go");
    commands.drain().unwrap();
    assert_eq!(world.row(1).attempts, 1, "nor is it tried before its time");

    assert_eq!(commands.release(PANICS).unwrap(), 1);
    assert_eq!(world.row(1).next_attempt_at, NOW);
    commands.drain().unwrap();
    assert_eq!(world.row(1).attempts, 2, "tried at once, and counted, so one that keeps failing still gives up");
}

#[test]
fn a_read_only_process_lets_nothing_go_as_it_tries_nothing() {
    let world = World::new();
    world.trash(1, ADA, 10, false, 1);
    world.change(1, |r| r.next_attempt_at = NOW + 40);
    assert_eq!(commands_of(&world, true).release(ADA).unwrap(), 0);
    assert_eq!(world.row(1).next_attempt_at, NOW + 40, "it waits for a full run");
}

#[test]
fn a_try_that_panics_at_its_last_attempt_lists_its_message_again() {
    let world = World::new();
    world.trash(1, PANICS, 10, false, MailCommands::MAX_ATTEMPTS - 1);
    commands(&world).drain().unwrap();
    let gave_up = world.row(1);
    assert_eq!(
        (gave_up.state.as_str(), gave_up.attempts, gave_up.last_error.as_deref()),
        ("error", MailCommands::MAX_ATTEMPTS, Some("Panic"))
    );
    assert_eq!(*world.listed_again.lock().unwrap(), [1]);
    assert_eq!(world.hidden.lock().unwrap().get(&1), None);
    assert_eq!(
        world.said(),
        [MailboxEvent::Restored {
            id: 1,
            account: PANICS.to_owned(),
            kind: "trash".to_owned(),
            why: "Panic".to_owned()
        }]
    );
}

#[test]
fn a_click_whose_try_panics_leaves_the_change_to_the_worker_at_once() {
    let world = World::new();
    world.trash(1, PANICS, 10, false, 0);
    assert_eq!(commands(&world).submit(&accepted(&world, 1)), Err(PANIC));
    let left = world.row(1);
    assert_eq!((left.state.as_str(), left.next_attempt_at, left.attempts), ("queued", 0, 0));
    assert_eq!(world.hidden.lock().unwrap().get(&1), Some(&vec![10]));
}

#[test]
fn a_try_after_the_answer_waits_behind_what_a_person_waits_for_and_one_that_wont_happen_goes_to_the_tray_told() {
    let world = World::new();
    world.trash(1, GONE, 10, false, 0);
    assert_eq!(commands(&world).submit_after_answer(&accepted(&world, 1), MailCommands::YIELD), Ok(Outcome::Removed));
    assert_eq!(*world.gated.lock().unwrap(), [Priority::AfterUser], "a body read waiting for the gate goes first");
    assert_eq!(*world.yielded.lock().unwrap(), [MailCommands::YIELD], "and one asked a moment after the answer");
    // No one waits on its answer: it stays for the tray, given up on, its message listed again, and the clients told.
    let given_up = world.row(1);
    assert_eq!((given_up.state.as_str(), given_up.last_error.as_deref()), ("error", Some("account removed")));
    assert_eq!(*world.listed_again.lock().unwrap(), [1]);
    assert_eq!(world.hidden.lock().unwrap().get(&1), None);
    assert_eq!(
        world.said(),
        [MailboxEvent::Restored {
            id: 1,
            account: GONE.to_owned(),
            kind: "trash".to_owned(),
            why: "account removed".to_owned()
        }]
    );
}

#[test]
fn a_click_whose_try_it_waits_for_goes_first_on_the_gate() {
    let world = World::new();
    world.trash(1, PANICS, 10, false, 0);
    assert_eq!(commands(&world).submit(&accepted(&world, 1)), Err(PANIC));
    assert_eq!(*world.gated.lock().unwrap(), [Priority::Interactive]);
    assert_eq!(*world.yielded.lock().unwrap(), [Duration::ZERO], "someone waits on it: it yields to nothing");
}

/// The change `id` as its asker's try has it: accepted, and claimed.
fn accepted(world: &World, id: i64) -> Accepted {
    let claimed = world.claim(id).unwrap();
    let account = world.row(id).account;
    Accepted { id: Some(id), account, created: true, reversal: None, claimed }
}

/// Two changes of one message of `account`'s, the first begun: a try at it may have reached the server.
fn two_of_one_message(account: &str) -> Arc<World> {
    let world = World::new();
    world.trash(1, account, 10, false, 0);
    world.trash(2, account, 10, false, 0);
    world.change(1, |r| r.begun = true);
    world.change(2, |r| "<1@example.test>".clone_into(&mut r.message_id));
    world
}

/// Asked again while its server may still be copying the message, a move would have it copied twice.
#[test]
fn a_change_waits_behind_one_of_its_message_its_server_may_still_be_at() {
    let world = two_of_one_message(SILENT);
    world.change(1, |r| r.silent_until = NOW + 60);
    let commands = commands(&world);
    let waits = |id: i64| (world.row(id).state, world.row(id).attempts);
    assert_eq!(commands.submit_after_answer(&accepted(&world, 2), MailCommands::YIELD), Ok(Outcome::Waiting));
    commands.drain().unwrap();
    assert_eq!([waits(1), waits(2)], [("queued".to_owned(), 0), ("queued".to_owned(), 0)], "no attempt counted");
    assert_eq!(*world.asked.lock().unwrap(), 0, "the server was left to it");

    world.now.fetch_add(60, Ordering::SeqCst);
    commands.drain().unwrap();
    assert_eq!(*world.asked.lock().unwrap(), 1, "asked for the first alone, and silent again");
    assert_eq!([world.row(1).attempts, world.row(2).attempts], [1, 0]);
    assert_eq!(world.row(1).silent_until, NOW + 120);
}

#[test]
fn a_change_its_server_went_silent_on_in_anothers_turn_is_left_alone_by_its_own() {
    let world = two_of_one_message(SILENT);
    let commands = commands(&world);
    let first = accepted(&world, 1);
    assert_eq!(commands.submit_after_answer(&accepted(&world, 2), MailCommands::YIELD), Ok(Outcome::Waiting));
    assert_eq!(*world.asked.lock().unwrap(), 1, "the first was carried before it, and heard nothing");
    assert_eq!(commands.submit_after_answer(&first, Duration::ZERO), Ok(Outcome::Waiting));
    assert_eq!(*world.asked.lock().unwrap(), 1, "its own try doesn't ask again at once");
}

/// Two tries on one gate, the second taking it as the first gives it up: what the first came to is there for it,
/// whether a person's or the worker's.
#[test]
fn what_a_try_came_to_is_known_to_the_one_that_has_the_gate_next() {
    for (account, state, asked) in [(SILENT, "queued", 1), (REFUSES, "error", 2)] {
        for workers in [false, true] {
            let world = two_of_one_message(account);
            let second = accepted(&world, 2);
            let after = world.clone();
            *world.next.lock().unwrap() = Some(Next(Box::new(move || {
                assert_eq!(after.row(1).state, state, "the first is concluded");
                commands(&after).submit_after_answer(&second, Duration::ZERO).unwrap();
            })));
            if workers {
                commands(&world).apply_one(1).unwrap();
            } else {
                commands(&world).submit_after_answer(&accepted(&world, 1), MailCommands::YIELD).unwrap();
            }
            assert_eq!(*world.asked.lock().unwrap(), asked, "{account}, {workers}: the first is not asked for again");
        }
    }
}

#[test]
fn a_change_taken_back_wakes_the_worker_for_what_waited_behind_it() {
    let world = World::new();
    world.trash(1, ADA, 10, false, 0);
    let commands = commands(&world);
    let worker = Queue::kicked(&commands);
    worker.wait(Duration::ZERO);
    commands.withdraw(1, false).unwrap();
    assert!(worker.wait(Duration::ZERO), "it would sleep on");
}

/// Backing off isn't silence: the server is at nothing, so a person's next change of the message is tried now, and
/// takes the one before along.
#[test]
fn a_change_backing_off_holds_back_no_later_one_a_person_asks() {
    let world = two_of_one_message(REFUSES);
    world.change(1, |r| r.next_attempt_at = NOW + 640);
    let commands = commands(&world);
    commands.drain().unwrap();
    assert_eq!(*world.asked.lock().unwrap(), 0, "the worker takes up neither before the first is due");
    assert_eq!(commands.submit_after_answer(&accepted(&world, 2), Duration::ZERO), Ok(Outcome::Refused));
    assert_eq!(*world.asked.lock().unwrap(), 2, "the one before, then this one");
    assert_eq!(world.row(1).next_attempt_at, NOW + 640, "what the first comes to is its own try's to say");
}
