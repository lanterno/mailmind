//! A person's move is answered once it is accepted, against an IMAP server on loopback: nothing is asked of the server
//! before the answer, and its try comes after it (`Filing::try_accepted`), so the words and the Undo offer wait for no
//! server. A change accepted isn't `begun` until a try opens a session, so an Undo that comes first asks no server.
//! The try leaves the gate a moment first (`MailCommands::YIELD`), so the next message's body, asked as the answer
//! comes, is read before it.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_kernel::errors::Fault;
use mm_mailbox::command_ports::{MoveAccount, MoveAccounts, Tokens};
use mm_mailbox::commands::{CommandParts, MailCommands};
use mm_mailbox::destination::Provider;
use mm_mailbox::filing::{Filing, FilingParts};
use mm_mailbox::gates::{Gates, Priority, Refused, Wait};
use mm_mailbox::ports::{FolderSyncs, Opened};
use mm_mailbox::server_ops::ServerOps;
use mm_mailbox::sync_ports::{Events, MailboxEvent};
use mm_server::gates::GateTime;
use stand_in::{ADA, World, note, with_pdf, world};

/// Ada's Inbox of two notes and her Archive, synced.
fn synced() -> World {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=2).map(|uid| (uid, note(uid))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    w
}

/// Whether the change `id` may have reached its server, as the database keeps it.
fn begun(w: &World, id: i64) -> bool {
    stand_in::database(w.home.path())
        .read(|c| c.query_row("SELECT begun FROM mail_commands WHERE id=?", [id], |r| r.get(0)))
        .unwrap()
}

#[test]
fn a_move_is_answered_before_its_server_is_asked_and_its_try_lands_after() {
    let w = synced();
    let mark = w.imap.mark();
    let (said, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 1), None, Some("m-1"), None).unwrap();
    assert_eq!(
        (&said["msg"], &said["status"], &said["undoable"]),
        (&"archived".into(), &"accepted".into(), &true.into())
    );
    assert!(w.imap.since(mark, ADA).is_empty(), "nothing asked of the server before the answer");
    assert!(!begun(&w, 1), "no try has opened a session");
    w.app.filing.try_accepted(accepting);
    assert_eq!(w.imap.ids_in(ADA, "Archive"), ["<note-1@example.test>"]);
    assert_eq!(w.app.commands.list_open(50).unwrap()["waiting"], 0);
}

#[test]
fn an_undo_before_the_try_asks_no_server_and_the_try_then_moves_nothing() {
    let w = synced();
    let (_, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 2), None, Some("m-1"), None).unwrap();
    let mark = w.imap.mark();
    let undone = w.app.undo.undo_last().unwrap();
    assert_eq!(undone["ok"], true, "{undone}");
    assert!(w.imap.since(mark, ADA).is_empty(), "the change never began, so its Undo asked nothing");
    w.app.filing.try_accepted(accepting);
    assert!(w.imap.ids_in(ADA, "Archive").is_empty(), "its try found it taken back");
    assert_eq!(w.imap.ids_in(ADA, "INBOX").len(), 2);
}

/// Where in all the server heard the first command of Ada's that `is` picks out.
fn heard_at(w: &World, is: impl Fn(&str) -> bool) -> Option<usize> {
    w.imap.held().heard.iter().position(|h| h.user == ADA && is(&h.command))
}

/// The gates' time, standing still until a test moves it on, and how often a gate has looked at it.
#[derive(Debug)]
struct StandingStill {
    from: Instant,
    passed: Mutex<Duration>,
    looked: AtomicUsize,
}

impl StandingStill {
    fn new() -> StandingStill {
        StandingStill { from: Instant::now(), passed: Mutex::default(), looked: AtomicUsize::new(0) }
    }

    fn pass(&self, how_long: Duration) {
        *self.passed.lock().unwrap() += how_long;
    }

    fn looked(&self) -> usize {
        self.looked.load(Ordering::SeqCst)
    }
}

impl GateTime for StandingStill {
    fn now(&self) -> Instant {
        self.looked.fetch_add(1, Ordering::SeqCst);
        self.from + *self.passed.lock().unwrap()
    }
}

#[test]
fn a_body_asked_a_moment_after_the_answer_comes_back_before_the_moves_try() {
    // Each too large for the opening a sync reads to hold it whole, so each is fetched as it is opened.
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=2).map(|uid| (uid, with_pdf(uid, "The plans, attached.", 100))));
    imap.add(ADA, "Archive", []);
    // The gates' time stands still, so the try's yield lasts until the test lets it end, however slow the machine.
    let time = Arc::new(StandingStill::new());
    let w = stand_in::world_timed(imap, &[ADA], &[], time.clone());
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    let (_, accepting) = w.app.filing.file("archive", w.pk(ADA, "INBOX", 1), None, Some("m-1"), None).unwrap();
    let next = w.pk(ADA, "INBOX", 2);
    let tried = |c: &str| c.starts_with("UID MOVE") || c.starts_with("UID COPY");
    let looked = time.looked();
    std::thread::scope(|scope| {
        let trying = scope.spawn(|| w.app.filing.try_accepted(accepting));
        // The answer has gone and the try has asked for the gate; then the person opens the next message.
        stand_in::until(|| time.looked() > looked);
        let opened = w.app.reading.bodies.message_body(next, false).unwrap();
        assert!(opened["ok"].as_bool().unwrap(), "{opened}");
        assert_eq!(heard_at(&w, tried), None, "the try held back");
        assert!(!trying.is_finished(), "and is yielding still");
        // Its yield over, it takes the gate.
        time.pass(MailCommands::YIELD);
        trying.join().unwrap();
    });
    let body = heard_at(&w, |c| c.starts_with("UID FETCH") && c.ends_with("BODY.PEEK[])")).unwrap();
    let moved = heard_at(&w, tried).unwrap();
    assert!(body < moved, "the body came back first, then the move was tried");
    assert_eq!(w.imap.ids_in(ADA, "Archive"), ["<plans-1@example.test>"]);
}

/// The app's gates, with how long each try asked to leave its gate first written down, in order.
#[derive(Debug)]
struct Yields {
    gates: Arc<dyn Gates>,
    asked: Mutex<Vec<Duration>>,
}

impl Gates for Yields {
    fn run(&self, account: &str, priority: Priority, wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        self.gates.run(account, priority, wait, job)
    }

    fn run_each(
        &self,
        accounts: &[&str],
        priority: Priority,
        wait: Wait,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.gates.run_each(accounts, priority, wait, job)
    }

    fn run_yielding(
        &self,
        account: &str,
        priority: Priority,
        wait: Wait,
        first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.asked.lock().unwrap().push(first);
        self.gates.run_yielding(account, priority, wait, first, job)
    }

    fn held(&self, account: &str) -> bool {
        self.gates.held(account)
    }

    fn holds(&self, account: &str) -> bool {
        self.gates.holds(account)
    }
}

/// The accounts a change needs, from the app's Directory, as the app reads them.
#[derive(Debug)]
struct Accounts(Arc<mm_accounts::Directory>);

impl MoveAccounts for Accounts {
    fn move_account(&self, email: &str) -> Result<Option<MoveAccount>, Fault> {
        Ok(self.0.get(email)?.map(|a| MoveAccount {
            provider: Provider::of_kind(&a.kind),
            trash: a.trash,
            email: a.email,
        }))
    }

    fn emails(&self) -> Result<Vec<String>, Fault> {
        Ok(self.0.accounts()?.into_iter().map(|a| a.email).collect())
    }
}

/// Names, each its own.
#[derive(Debug, Default)]
struct Counted(AtomicU64);

impl Tokens for Counted {
    fn hex(&self, bytes: usize) -> String {
        format!("{:0width$x}", self.0.fetch_add(1, Ordering::SeqCst), width = bytes * 2)
    }
}

/// No folder opens here, and none is read again.
#[derive(Debug)]
struct NoSyncs;

impl FolderSyncs for NoSyncs {
    fn on_open(&self, _account: &str, _folder: &str) -> Result<Opened, Fault> {
        Ok(Opened::Done)
    }

    fn scanning_first(&self, _account: &str, _folder: &str) -> Result<bool, Fault> {
        Ok(false)
    }

    fn read_again(&self, _account: &str, _folder: &str, _message_ids: &[String]) {}
}

#[derive(Debug)]
struct Unheard;

impl Events for Unheard {
    fn publish(&self, _event: MailboxEvent) {}
}

/// The app's Filing, on the app's database, server and gates, with each yield its tries ask for written down. The
/// yields are counted rather than timed: a loaded machine stretches the tries' own exchanges and commits as much as
/// a yield, so a request's time can't tell one yield from five.
fn filing_counting_yields(w: &World) -> (Filing, Arc<Yields>) {
    let gates = Arc::new(Yields { gates: w.app.gates.clone(), asked: Mutex::default() });
    let tokens: Arc<dyn Tokens> = Arc::new(Counted::default());
    let commands = Arc::new(MailCommands::new(CommandParts {
        store: Arc::new(stand_in::database(w.home.path())),
        accounts: Arc::new(Accounts(w.app.directory.clone())),
        server: ServerOps::new(w.app.kept.clone(), false),
        gates: gates.clone(),
        clock: w.app.clock.clone(),
        events: Arc::new(Unheard),
        tokens: tokens.clone(),
        read_only: false,
    }));
    let filing = Filing::new(FilingParts {
        commands,
        ingest: w.app.ingest.clone(),
        syncs: Arc::new(NoSyncs),
        folders: w.app.folders.clone(),
        gates: gates.clone(),
        clock: w.app.clock.clone(),
        events: Arc::new(Unheard),
        tokens,
        stats: w.app.stats.clone(),
    });
    (filing, gates)
}

#[test]
fn rows_filed_together_yield_once_before_their_first_try_and_none_after() {
    let imap = stand_in::Imap::start();
    imap.add(ADA, "INBOX", (1..=5).map(|uid| (uid, note(uid))));
    imap.add(ADA, "Archive", []);
    let w = world(imap, &[ADA], &[]);
    w.app.syncing.sync_once();
    w.app.folders.of_account(ADA).unwrap();
    let key = |uid: u32| -> i64 {
        stand_in::database(w.home.path())
            .read(|c| {
                c.query_row(
                    "SELECT message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=?",
                    (ADA, uid),
                    |r| r.get(0),
                )
            })
            .unwrap()
    };
    let rows: Vec<_> = (1..=5).map(|uid| ((key(uid), "INBOX".to_owned(), Some(i64::from(uid))), false)).collect();
    let (filing, gates) = filing_counting_yields(&w);
    let (said, accepting) = filing.file_many("archive", &rows, None, None).unwrap();
    assert_eq!(said["count"], 5);
    let started = Instant::now();
    filing.try_accepted(accepting);
    let took = started.elapsed();
    assert_eq!(w.imap.ids_in(ADA, "Archive").len(), 5);
    let none = Duration::ZERO;
    assert_eq!(
        *gates.asked.lock().unwrap(),
        [MailCommands::YIELD, none, none, none, none],
        "the first try yielded, and the rest went straight after it"
    );
    assert!(took >= MailCommands::YIELD, "the gate held the first try back: {took:?}");
}
