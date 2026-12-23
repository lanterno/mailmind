//! `mailmind-server` as a signal ends it (#85, #56): the program itself, on an empty data directory of its own, with a
//! key of its own in MAILMIND_DB_KEY, sent Ctrl-C's SIGINT or a SIGTERM. With no account it asks no Keychain and no
//! mail server: it ends at once, by stopping, never by a panic or a refusal; the database it made opens afterwards and
//! passes SQLite's integrity check and the program's own `db check-upgrade`, whatever write-ahead log the end left
//! beside it; and it wrote only in its data directory. With an account on a server on loopback, whose password a
//! variable holds, it stops as a quit does: it stops serving, logs out the connection it kept for the account's jobs,
//! and exits 0; and where that server says nothing it doesn't wait for it.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use mm_kernel::seams::{Outside, Tripped};
use stand_in::{ADA, Imap, PASSWORD, with_pdf};

mod stand_in;

/// A key of this file's own, as MAILMIND_DB_KEY gives one: 64 hex digits.
const KEY: &str = "7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c7c";
const KEY_BYTES: [u8; 32] = [0x7c; 32];
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
/// What the server says on standard error once it serves, before its port.
const SERVING: &str = "MailMind at http://127.0.0.1:";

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

/// The program serving, in a folder holding its data directory (`home`), its user's home (`user`) and its temporary
/// files (`tmp`), which is also where it runs: anything it wrote by a relative path, under its home or to a
/// temporary file shows there.
#[derive(Debug)]
struct Running {
    child: Child,
    port: u16,
    sandbox: tempfile::TempDir,
    /// What it says on standard error, read as it comes so it never waits on a full pipe.
    said: Receiver<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The program over the sandbox's data directory, given nothing of this process's environment.
fn program(sandbox: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mailmind-server"));
    command
        .current_dir(sandbox)
        .env_clear()
        .env("MAILMIND_HOME", sandbox.join("home"))
        .env("MAILMIND_DB_KEY", KEY)
        .env("HOME", sandbox.join("user"))
        .env("TMPDIR", sandbox.join("tmp"));
    command
}

fn serving() -> Running {
    serving_with(|_| {}, &[])
}

/// The program serving, once `prepare` has written what it wants in the data directory, with `more` of the
/// environment.
fn serving_with(prepare: impl FnOnce(&Path), more: &[(&str, &str)]) -> Running {
    let sandbox = tempfile::tempdir().unwrap();
    for folder in ["home", "user", "tmp"] {
        std::fs::create_dir(sandbox.path().join(folder)).unwrap();
    }
    prepare(&sandbox.path().join("home"));
    // Port 0: whichever is free, which it says as it starts.
    let mut child = program(sandbox.path())
        .envs(more.iter().copied())
        .arg("0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (say, said) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if say.send(line).is_err() {
                return;
            }
        }
    });
    let mut running = Running { child, port: 0, sandbox, said };
    let deadline = Instant::now() + Duration::from_secs(60);
    while running.port == 0 {
        match running.said.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                if let Some(port) = line.strip_prefix(SERVING) {
                    running.port = port.trim().parse().unwrap();
                }
            }
            Err(_) => panic!("mailmind-server never said it was serving"),
        }
    }
    running
}

fn send(child: &Child, signal: i32) {
    let sent = Command::new("kill").args([format!("-{signal}"), child.id().to_string()]).status().unwrap();
    assert!(sent.success());
}

/// How it ended. The wait is one-sided: it ends in a moment, and a server still running half a minute on never will.
fn ended(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "still running 30 seconds after the signal");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn names(folder: &Path) -> BTreeSet<String> {
    std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

/// The data files at the repo root, where a server given no MAILMIND_HOME keeps them.
fn at_the_repo_root() -> BTreeSet<String> {
    names(&mm_server::environment::repo_root())
        .into_iter()
        .filter(|name| name.starts_with("mailmind.") || name == "backups")
        .collect()
}

fn set(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|name| (*name).to_owned()).collect()
}

/// Sent `signal`, the server ends by it or by stopping, and leaves a whole database and nothing outside its data
/// directory.
fn it_ends_and_leaves_its_data_whole(signal: i32) {
    let before = at_the_repo_root();
    let mut running = serving();
    assert!(TcpStream::connect(("127.0.0.1", running.port)).is_ok(), "it was serving");
    send(&running.child, signal);
    let status = ended(&mut running.child);
    // By stopping: never a panic's 101, a refusal's 1, or the signal's own sudden end.
    assert_eq!(status.code(), Some(0), "{status:?}");
    assert!(TcpStream::connect(("127.0.0.1", running.port)).is_err(), "nothing serves there any more");

    // Only in its data directory: the database, what SQLite keeps beside one, and the log.
    let sandbox = running.sandbox.path();
    let home = sandbox.join("home");
    assert_eq!(names(sandbox), set(&["home", "user", "tmp"]));
    assert_eq!(names(&sandbox.join("user")), set(&[]));
    assert_eq!(names(&sandbox.join("tmp")), set(&[]));
    let kept = names(&home);
    assert!(kept.is_superset(&set(&["mailmind.db", "mailmind.log"])), "{kept:?}");
    assert!(kept.is_subset(&set(&["mailmind.db", "mailmind.db-wal", "mailmind.db-shm", "mailmind.log"])), "{kept:?}");
    assert_eq!(at_the_repo_root(), before);

    // The database opens with its key, whatever log the end left hot beside it, whole and at the newest schema.
    let database = its_database(&home);
    let whole: String = database.read(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get(0))).unwrap();
    assert_eq!(whole, "ok");
    assert_eq!(database.version().unwrap(), Some(mm_store::schema::VERSION));
    // And the program's own check of it passes.
    let checked = program(sandbox).args(["db", "check-upgrade"]).output().unwrap();
    assert_eq!(checked.status.code(), Some(0), "{}", String::from_utf8_lossy(&checked.stdout));
}

#[test]
fn ctrl_c_ends_it_and_leaves_its_data_whole() {
    it_ends_and_leaves_its_data_whole(SIGINT);
}

#[test]
fn a_sigterm_ends_it_and_leaves_its_data_whole() {
    it_ends_and_leaves_its_data_whole(SIGTERM);
}

/// The variable that holds Ada's password, as an account's `{"env": ...}` credential names it.
const PASSWORD_VARIABLE: &str = "MAILMIND_TEST_ADA_PASSWORD";

/// Writes the config of Ada's account, on the server at `port` of loopback.
fn ada_on(port: u16) -> impl FnOnce(&Path) {
    let config = serde_json::json!({"accounts": [{
        "email": ADA, "type": "imap", "host": "127.0.0.1", "port": port, "starttls": false,
        "credential": {"env": PASSWORD_VARIABLE},
    }]});
    move |home| std::fs::write(home.join("mailmind.config.json"), config.to_string()).unwrap()
}

/// The database the program made in `home`.
fn its_database(home: &Path) -> mm_store::Database {
    mm_store::Database::new(home.join("mailmind.db"), mm_store::DbKey::from_bytes(KEY_BYTES), Arc::new(Open))
}

/// A GET of `path` from the server on `port`, as the page sends one: its status line.
fn get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\n\r\n"
    );
    std::io::Write::write_all(&mut stream, request.as_bytes()).unwrap();
    let mut said = String::new();
    BufReader::new(stream).read_line(&mut said).unwrap();
    said.trim_end().to_owned()
}

#[test]
fn a_signal_stops_it_serving_and_it_exits_as_a_quit_does() {
    for signal in [SIGINT, SIGTERM] {
        // A message too large for the opening a sync reads to hold it whole, so opening it is a job on Ada's gate,
        // on the connection kept for her.
        let imap = Imap::start();
        imap.add(ADA, "INBOX", [(1, with_pdf(1, "The plans, attached.", 100))]);
        let mut running = serving_with(ada_on(imap.port), &[(PASSWORD_VARIABLE, PASSWORD)]);
        let home = running.sandbox.path().join("home");

        // Its first sync stores the message; then it is opened, as the page opens one.
        let deadline = Instant::now() + Duration::from_secs(60);
        let key: i64 = loop {
            let stored = its_database(&home).read(|c| {
                c.query_row(
                    "SELECT message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=1",
                    [ADA],
                    |r| r.get(0),
                )
            });
            if let Ok(key) = stored {
                break key;
            }
            assert!(Instant::now() < deadline, "the first sync never stored the message");
            std::thread::sleep(Duration::from_millis(50));
        };
        let opened = get(running.port, &format!("/api/message/body?key={key}&folder=INBOX&uid=1"));
        assert_eq!(opened, "HTTP/1.1 200 OK");
        // The connection it came on: kept, still open.
        let whole_bodies: Vec<usize> = imap
            .sent_on(ADA, "UID FETCH")
            .into_iter()
            .filter(|(_, command)| command.contains("BODY.PEEK[]") && !command.contains("BODY.PEEK[]<"))
            .map(|(connection, _)| connection)
            .collect();
        let kept = *whole_bodies.last().expect("the message was fetched whole as it opened");
        assert!(!imap.held().ended.contains(&kept), "the connection is kept between jobs");
        assert!(!imap.sent_on(ADA, "LOGOUT").iter().any(|(on, _)| *on == kept));

        send(&running.child, signal);
        let status = ended(&mut running.child);
        // `serve` came back: it stopped serving, and `App::stop` logged the kept connection out.
        assert_eq!(status.code(), Some(0), "signal {signal}: {status:?}");
        assert!(TcpStream::connect(("127.0.0.1", running.port)).is_err(), "nothing serves there any more");
        assert!(imap.sent_on(ADA, "LOGOUT").iter().any(|(on, _)| *on == kept), "signal {signal}: no LOGOUT on it");
    }
}

/// Its first sync waits a minute for an answer that never comes, but no longer than a moment once it is told to stop.
#[test]
fn a_signal_waits_out_no_server_that_says_nothing() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut running = serving_with(ada_on(silent.local_addr().unwrap().port()), &[(PASSWORD_VARIABLE, PASSWORD)]);
    let (taken, connection) = mpsc::channel();
    std::thread::spawn(move || taken.send(silent.accept().unwrap()));
    let _open = connection.recv_timeout(Duration::from_secs(60)).expect("its first sync connects");
    send(&running.child, SIGTERM);
    assert_eq!(ended(&mut running.child).code(), Some(0));
}
