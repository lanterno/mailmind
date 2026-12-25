//! Undo of a group on the store's stack: of a run of one kind and one account, as many go back at one turn of the
//! account's gate as their reverser takes, the rest one at a time, and what didn't go back is on the stack again for
//! another try.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Kind, READ_ONLY};
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::command_ports;
use mm_mailbox::gates::{Gates, Priority, Refused, Wait};
use mm_mailbox::sync_ports::{Events, MailboxEvent};
use mm_mailbox::undo::{self, NotReversed, Reverser, Undo, Went};
use mm_store::{Database, DbKey, Store};
use serde_json::{Value, json};

const ADA: &str = "ada@example.test";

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

fn database(dir: &Path) -> Database {
    let key = DbKey::from_bytes([0x5e; 32]);
    let path = dir.join("mailmind.db");
    Store::open(&path, &key).unwrap().create_list_tables().unwrap();
    let database = Database::new(path, key, Arc::new(Open));
    database
        .read(|c| {
            c.execute_batch(
                "CREATE TABLE undo_entries (id INTEGER PRIMARY KEY AUTOINCREMENT, grp TEXT, entry TEXT NOT NULL, \
                 created_at TEXT NOT NULL);",
            )
        })
        .unwrap();
    database
}

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

/// What the clients were told, by its topic.
#[derive(Debug, Default)]
struct Told(Mutex<Vec<&'static str>>);

impl Events for Told {
    fn publish(&self, event: MailboxEvent) {
        if let MailboxEvent::Page { topic, .. } = event {
            self.0.lock().unwrap().push(topic.name());
        }
    }
}

/// What was asked, in order: each turn of a gate, and each reversal.
#[derive(Debug, Default)]
struct Asked(Mutex<Vec<String>>);

impl Asked {
    fn note(&self, what: String) {
        self.0.lock().unwrap().push(what);
    }

    fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Debug)]
struct Watched(Arc<Asked>);

impl Gates for Watched {
    fn run(&self, account: &str, _: Priority, _: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        self.0.note(format!("gate {account}"));
        job();
        Ok(())
    }

    fn held(&self, _: &str) -> bool {
        false
    }
}

/// Reverses three `swept` entries at once and a `move` one alone. One whose `mid` is `missing` doesn't go back, and one
/// that is `apart` goes back only by itself; a run holding a `lost` one fails whole, one `refused` is a read-only
/// process's refusal, one that `panics` does, and one `unheard` is on a server that says nothing.
#[derive(Debug)]
struct Swept(Arc<Asked>);

fn mid(entry: &Value) -> &str {
    entry["message_id"].as_str().unwrap()
}

fn went_back(entry: &Value) -> bool {
    mid(entry) != "missing"
}

impl Reverser for Swept {
    fn reverses(&self, kind: &str) -> bool {
        matches!(kind, "swept" | "move")
    }

    fn reverse(&self, entry: &Value) -> Went {
        self.0.note(format!("one {}", mid(entry)));
        assert_ne!(mid(entry), "panics", "whose words could quote mail");
        match mid(entry) {
            "refused" => Err(READ_ONLY.into()),
            "unheard" => Err(NotReversed::Silence(Fault::new("Timeout"))),
            "unreached" => Err(NotReversed::Unreached(Fault::new("ConnectionRefused"))),
            _ => Ok(went_back(entry)),
        }
    }

    fn at_once(&self, kind: &str) -> usize {
        if kind == "swept" { 3 } else { 1 }
    }

    fn reverse_together(&self, entries: &[Value]) -> Vec<Option<Went>> {
        let mids: Vec<&str> = entries.iter().map(mid).collect();
        self.0.note(format!("together {}", mids.join(" ")));
        let all = |why: Fault| vec![Some(Err(why.into())); entries.len()];
        if mids.contains(&"lost") {
            return all(Fault::new("ConnectionLost"));
        }
        if mids.contains(&"refused") {
            return all(READ_ONLY);
        }
        entries.iter().map(|entry| (mid(entry) != "apart").then(|| Ok(went_back(entry)))).collect()
    }
}

fn child(kind: &str, account: &str, mid: &str) -> Value {
    json!({"kind": kind, "account": account, "message_id": mid, "label": "Swept junk"})
}

/// An Undo over a fresh stack holding one group of `children`, oldest first, and what it asks.
fn stack(dir: &Path, children: &[Value]) -> (Undo, Arc<Asked>) {
    let (undo, asked, _) = heard(dir, children);
    (undo, asked)
}

/// The same, and what its clients are told.
fn heard(dir: &Path, children: &[Value]) -> (Undo, Arc<Asked>, Arc<Told>) {
    let store = Arc::new(database(dir));
    command_ports::write(&*store, |tx| undo::push(tx, children, "ug-1", Frozen.now())).unwrap();
    let (asked, told) = (Arc::new(Asked::default()), Arc::new(Told::default()));
    let undo = Undo::new(
        store,
        Arc::new(Watched(asked.clone())),
        Arc::new(Frozen),
        told.clone(),
        vec![Arc::new(Swept(asked.clone()))],
    );
    (undo, asked, told)
}

fn mids(entry: &Value) -> Vec<&str> {
    entry["children"].as_array().unwrap().iter().map(mid).collect()
}

#[test]
fn a_run_of_one_kind_and_one_account_goes_back_together_newest_first_and_the_rest_one_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let children = [
        child("swept", ada, "m1"),
        child("swept", ada, "missing"),
        child("move", ada, "m3"),
        child("swept", ada, "m4"),
        child("swept", ada, "m5"),
        child("swept", "bea@example.test", "m6"),
    ];
    let (undo, asked) = stack(dir.path(), &children);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.reversed, done.failed, done.label.as_deref()), (5, 1, Some("Swept junk")));
    assert_eq!(
        asked.all(),
        [
            "gate bea@example.test",
            "one m6",
            "gate ada@example.test",
            "together m5 m4",
            "gate ada@example.test",
            "one m3",
            "gate ada@example.test",
            "together missing m1",
        ]
    );
    let [left] = &undo.entries().unwrap()[..] else { panic!("one group left") };
    assert_eq!((left["group"].clone(), mids(left)), (json!("ug-1"), vec!["missing"]));
}

/// Thousands go back a turn of the gate at a time, so what a person waits for goes between, and the clients hear of
/// each turn but the last with it all.
#[test]
fn a_long_run_goes_back_in_turns_each_told_of_and_what_cant_go_with_the_others_goes_next() {
    let dir = tempfile::tempdir().unwrap();
    let mids = ["m1", "m2", "m3", "m4", "apart", "m6", "m7"];
    let children: Vec<Value> = mids.iter().map(|mid| child("swept", ADA, mid)).collect();
    let (undo, asked, told) = heard(dir.path(), &children);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.reversed, done.failed), (7, 0));
    let turns: Vec<String> = asked.all().into_iter().filter(|asked| !asked.starts_with("gate")).collect();
    assert_eq!(turns, ["together m7 m6 apart", "one apart", "together m4 m3 m2", "one m1"]);
    let back = ["undo-done", "commands-changed"];
    assert_eq!(*told.0.lock().unwrap(), [&back[..], &back, &back, &["undo-gone"]].concat());
}

#[test]
fn a_run_that_fails_whole_is_on_the_stack_again_and_stops_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let children = [child("swept", ada, "m1"), child("swept", ada, "lost"), child("move", ada, "m3")];
    let (undo, asked) = stack(dir.path(), &children);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.reversed, done.failed), (1, 2));
    assert_eq!(asked.all(), ["gate ada@example.test", "one m3", "gate ada@example.test", "together lost m1"]);
    let [left] = &undo.entries().unwrap()[..] else { panic!("one group left") };
    assert_eq!(mids(left), ["m1", "lost"]);
    // Nothing of it going back says what stopped it, and all of it waits for another try.
    assert_eq!(undo.undo_group("ug-1"), Err(Failure::Fault(Fault::new("ConnectionLost"))));
    assert_eq!(mids(&undo.entries().unwrap()[0]), ["m1", "lost"]);
}

/// A server that says nothing is waited out once: the rest of its account's stay on the stack unasked.
#[test]
fn a_silent_server_is_asked_once_and_every_other_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let bea = "bea@example.test";
    let children =
        [child("swept", ADA, "m1"), child("move", bea, "m2"), child("move", ADA, "m3"), child("move", ADA, "unheard")];
    let (undo, asked) = stack(dir.path(), &children);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.reversed, done.failed), (1, 3));
    assert_eq!(asked.all(), ["gate ada@example.test", "one unheard", "gate bea@example.test", "one m2"]);
    assert_eq!(mids(&undo.entries().unwrap()[0]), ["m1", "m3", "unheard"]);
}

#[test]
fn a_group_its_server_kept_from_going_back_says_why_and_waits_on_the_stack() {
    for (stopped, why) in [("unheard", "didn\u{2019}t answer in time"), ("unreached", "couldn\u{2019}t be reached")] {
        let dir = tempfile::tempdir().unwrap();
        let (undo, _) = stack(dir.path(), &[child("move", "ada@example.test", stopped)]);
        let Err(Failure::Problem(no)) = undo.undo_group("ug-1") else { panic!("{stopped}: it went back") };
        assert_eq!(no.kind, Kind::Unreachable);
        assert_eq!(no.said, format!("Couldn\u{2019}t undo: the mail server {why}. Try again in a moment."));
        assert_eq!(undo.entries().unwrap().len(), 1);
    }
}

#[test]
fn a_group_whose_messages_have_all_moved_on_is_a_refusal_and_waits_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let (undo, _) = stack(dir.path(), &[child("move", ada, "missing"), child("swept", ada, "missing")]);
    assert!(matches!(undo.undo_group("ug-1"), Err(Failure::Problem(no)) if no.kind == Kind::Conflict));
    assert_eq!(undo.entries().unwrap().len(), 1);
}

#[test]
fn a_group_a_read_only_process_refuses_whole_says_so_and_waits_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let children = [child("swept", ada, "refused"), child("move", ada, "refused")];
    let (undo, _) = stack(dir.path(), &children);
    assert_eq!(undo.undo_group("ug-1"), Err(Failure::Fault(READ_ONLY)));
    let [left] = &undo.entries().unwrap()[..] else { panic!("the group, still to undo") };
    assert_eq!(mids(left), ["refused", "refused"]);
}

#[test]
fn what_went_back_of_a_group_a_read_only_process_refused_in_part_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let children = [
        child("swept", ada, "m0"),
        child("swept", ada, "refused"),
        child("move", ada, "missing"),
        child("move", ada, "refused"),
        child("move", ada, "m2"),
    ];
    let (undo, _) = stack(dir.path(), &children);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.reversed, done.failed), (1, 4));
    // Of the four, three wait for a full run (the refused move, and the run of two swept it refused whole): pressing
    // Undo again here would only meet the same refusal. The one that went missing is no read-only refusal.
    assert_eq!(done.waiting_for_full_run, 3);
    assert_eq!(mids(&undo.entries().unwrap()[0]), ["m0", "refused", "missing", "refused"]);
}

#[test]
fn a_group_that_went_back_whole_or_failed_for_no_read_only_refusal_says_none_waits_for_a_full_run() {
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let (undo, _) = stack(dir.path(), &[child("move", ada, "missing"), child("move", ada, "m2")]);
    let done = undo.undo_group("ug-1").unwrap();
    assert_eq!((done.failed, done.waiting_for_full_run), (1, 0));
}

#[test]
fn an_entry_that_names_no_account_goes_back_on_no_gate() {
    // A snooze's names none, and asks no server anything to go back: it waits for no account's gate, let alone all.
    let dir = tempfile::tempdir().unwrap();
    let ada = "ada@example.test";
    let alone = json!({"kind": "move", "message_id": "m1", "label": "Snoozed"});
    let (undo, asked) = stack(dir.path(), &[alone, child("move", ada, "m2")]);
    undo.undo_group("ug-1").unwrap();
    assert_eq!(asked.all(), ["gate ada@example.test", "one m2", "one m1"]);
}

#[test]
fn one_that_panics_is_on_the_stack_again_and_stops_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let (undo, _) = stack(dir.path(), &[child("move", ADA, "m1"), child("move", ADA, "panics")]);
    let undone = undo.undo_last().unwrap();
    assert_eq!((undone.reversed, undone.failed), (1, 1));
    assert_eq!(undo.entries().unwrap().iter().map(mids).collect::<Vec<_>>(), [["panics"]]);
}

/// Puts one more of its group on the stack as it reverses one, which doesn't go back.
#[derive(Debug)]
struct Meanwhile(Arc<Database>);

impl Reverser for Meanwhile {
    fn reverses(&self, _kind: &str) -> bool {
        true
    }

    fn reverse(&self, _entry: &Value) -> Went {
        command_ports::write(&*self.0, |tx| undo::push(tx, &[child("move", ADA, "since")], "swept", Frozen.now()))?;
        Ok(false)
    }
}

/// A sweep's ways back go on the stack an account at a time, and a person may file something in between, or press Undo:
/// they are one entry all the same, which one Undo takes back whole.
#[test]
fn what_is_pushed_under_a_group_joins_it_wherever_it_stands() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(database(dir.path()));
    for (group, mid) in [("swept", "m1"), ("filed", "m2"), ("swept", "m3")] {
        command_ports::write(&*store, |tx| undo::push(tx, &[child("move", ADA, mid)], group, Frozen.now())).unwrap();
    }
    let gates = Arc::new(Watched(Arc::new(Asked::default())));
    let undo = Undo::new(
        store.clone(),
        gates,
        Arc::new(Frozen),
        Arc::<Told>::default(),
        vec![Arc::new(Meanwhile(store.clone()))],
    );
    let stands = || undo.entries().unwrap().iter().map(|entry| mids(entry).join(" ")).collect::<Vec<_>>();
    assert_eq!(stands(), ["m1 m3", "m2"], "oldest first");
    assert!(undo.undo_group("swept").is_err());
    assert_eq!(stands(), ["m2", "m1 m3 since since"], "with what came as they were tried, one for each");
}
