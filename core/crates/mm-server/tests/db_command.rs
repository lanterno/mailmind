//! `mailmind-server db check-upgrade [--db PATH]`: the core's migrations tried on a copy of the data directory's
//! database, or the one named, with the key the server reads and never a new one; its exit status the verdict. And
//! `db compact` and `db rethread`, which change that database itself (`mm-store/tests/maintenance.rs`). Every
//! database here is a new, fictional one in a temp directory, and every run gives MAILMIND_DB_KEY, so no Keychain
//! is asked but the test's own. And `db snapshot`, and each with `--all-people` over fictional webmail people, each
//! with their own key sealed under a test's install key.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::Seams;
use mm_server::db_command::run;
use mm_server::environment::Environment;
use mm_server::real::Sanitizing;
use mm_server::sealed_keychain::SealedKeychain;
use mm_store::schema::VERSION;
use mm_store::upgrade_check::Verdict;
use mm_store::{Database, DbKey};

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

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

/// A Keychain that holds nothing, keeps nothing, and remembers being asked.
#[derive(Debug, Default)]
struct Empty {
    asked: AtomicBool,
    kept: AtomicBool,
}

impl Keychain for Empty {
    fn find(&self, _item: &str) -> Result<Option<Secret>, KeychainProblem> {
        self.asked.store(true, Ordering::SeqCst);
        Ok(None)
    }

    fn put(&self, _item: &str, _secret: &Secret) -> Result<(), KeychainProblem> {
        self.kept.store(true, Ordering::SeqCst);
        Err(KeychainProblem)
    }
}

const USAGE: &str = "usage: mailmind-server db check-upgrade|compact|rethread [--db PATH | --all-people], or \
                     mailmind-server db snapshot --to DIR [--db PATH | --all-people]";

const KEY: &str = "5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e";

fn seams(keychain: Arc<Empty>) -> Seams {
    Seams {
        clock: Arc::new(Frozen),
        outside: Arc::new(Open),
        keychain,
        sanitizer: Arc::new(Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        sign_in: mm_server::account_tokens::SignInApps::default(),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    }
}

/// A database the core made in `home`, holding a muted thread.
fn made(home: &Path) {
    let path = home.join("mailmind.db");
    let database = Database::new(path, DbKey::from_hex(KEY).unwrap(), Arc::new(Open));
    database.ready(&Frozen).unwrap();
    database
        .write(|c| {
            c.execute("INSERT INTO muted(account, thread_id, muted_at) VALUES ('ada@example.test', 't1', 'now')", [])
        })
        .unwrap();
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

fn checked(words: &[&str], environment: &Environment, keychain: Arc<Empty>) -> (Result<Verdict, String>, String) {
    let mut lines = Vec::new();
    let verdict = run(&args(words), environment, &seams(keychain), &mut |line| lines.push(line.to_owned()));
    (verdict, lines.join("\n"))
}

#[test]
fn it_checks_the_data_directorys_database_with_the_key_the_server_reads() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let home_text = home.path().to_str().unwrap();
    let environment = Environment::from_pairs([("MAILMIND_HOME", home_text), ("MAILMIND_DB_KEY", KEY)]);
    let keychain = Arc::new(Empty::default());
    let (verdict, report) = checked(&["check-upgrade"], &environment, keychain.clone());
    assert_eq!(verdict, Ok(Verdict::Passed), "{report}");
    assert!(
        // The core made it at its newest version, so a check of it migrates nothing.
        report.starts_with(&format!("A copy of the database, migrated from version {VERSION} to {VERSION}:")),
        "{report}"
    );
    assert!(report.contains("every table kept its rows: yes"), "{report}");
    assert!(!keychain.asked.load(Ordering::SeqCst));
}

#[test]
fn it_checks_the_database_named() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let path = home.path().join("mailmind.db");
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", KEY)]);
    let (verdict, report) =
        checked(&["check-upgrade", "--db", path.to_str().unwrap()], &environment, Arc::new(Empty::default()));
    assert_eq!(verdict, Ok(Verdict::Passed), "{report}");
    // Where it is, and what it holds, are said nowhere.
    assert!(!report.contains(home.path().to_str().unwrap()) && !report.contains("t1"), "{report}");
}

#[test]
fn with_no_database_there_is_nothing_to_check_and_no_key_is_looked_for() {
    let home = tempfile::tempdir().unwrap();
    let environment = Environment::from_pairs([("MAILMIND_HOME", home.path().to_str().unwrap())]);
    let keychain = Arc::new(Empty::default());
    let (verdict, report) = checked(&["check-upgrade"], &environment, keychain.clone());
    assert_eq!(verdict, Ok(Verdict::CannotRun));
    assert_eq!(report, "No database to check.");
    assert!(!keychain.asked.load(Ordering::SeqCst));
    assert!(!home.path().join("mailmind.db").exists());
}

#[test]
fn with_no_key_it_makes_none() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let environment = Environment::from_pairs([("MAILMIND_HOME", home.path().to_str().unwrap())]);
    let keychain = Arc::new(Empty::default());
    let (verdict, _) = checked(&["check-upgrade"], &environment, keychain.clone());
    assert!(verdict.unwrap_err().contains("no database key"));
    assert!(keychain.asked.load(Ordering::SeqCst) && !keychain.kept.load(Ordering::SeqCst));
}

#[test]
fn anything_else_is_told_how_to_ask() {
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", KEY)]);
    for words in [
        &[][..],
        &["encrypt"],
        &["check-upgrade", "--dbx", "x"],
        &["check-upgrade", "--db"],
        &["compact", "x"],
        &["snapshot"],
        &["snapshot", "--to"],
        &["snapshot", "--db", "x"],
        &["compact", "--to", "x"],
        &["rethread", "--db", "x", "--all-people"],
        &["snapshot", "--to", "x", "--all-people", "--all-people"],
        &["snapshot", "--to", "x", "--to", "y"],
    ] {
        let (verdict, _) = checked(words, &environment, Arc::new(Empty::default()));
        assert_eq!(verdict, Err(USAGE.to_owned()), "{words:?}");
    }
}

#[test]
fn it_compacts_and_rethreads_the_data_directorys_database_or_the_one_named() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let home_text = home.path().to_str().unwrap();
    let path = home.path().join("mailmind.db");
    let path = path.to_str().unwrap();
    let here = Environment::from_pairs([("MAILMIND_HOME", home_text), ("MAILMIND_DB_KEY", KEY)]);
    let named = Environment::from_pairs([("MAILMIND_DB_KEY", KEY)]);
    for (words, environment) in [
        (&["compact"][..], &here),
        (&["rethread"], &here),
        (&["compact", "--db", path], &named),
        (&["rethread", "--db", path], &named),
    ] {
        let keychain = Arc::new(Empty::default());
        let (verdict, report) = checked(words, environment, keychain.clone());
        assert_eq!(verdict, Ok(Verdict::Passed), "{words:?}: {report}");
        let starts =
            if words[0] == "compact" { "The database went from " } else { "Regrouped 0 messages in 0 accounts" };
        assert!(report.starts_with(starts), "{report}");
        assert!(!report.contains(home_text) && !report.contains("t1"), "{report}");
        assert!(!keychain.asked.load(Ordering::SeqCst));
    }
}

#[test]
fn with_no_database_there_is_nothing_to_compact_or_rethread_and_no_key_is_looked_for() {
    let home = tempfile::tempdir().unwrap();
    let environment = Environment::from_pairs([("MAILMIND_HOME", home.path().to_str().unwrap())]);
    for command in ["compact", "rethread"] {
        let keychain = Arc::new(Empty::default());
        let (verdict, report) = checked(&[command], &environment, keychain.clone());
        assert_eq!((verdict, report.as_str()), (Ok(Verdict::CannotRun), "No database to work on."));
        assert!(!keychain.asked.load(Ordering::SeqCst));
    }
    assert!(!home.path().join("mailmind.db").exists());
}

/// The program itself, over `home`, with the key given.
fn program(home: &Path, words: &[&str]) -> (Option<i32>, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_mailmind-server"))
        .args(words)
        .env("MAILMIND_HOME", home)
        .env("MAILMIND_DB_KEY", KEY)
        .output()
        .unwrap();
    (done.status.code(), String::from_utf8(done.stdout).unwrap())
}

#[test]
fn the_program_exits_with_the_verdict() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(program(home.path(), &["db", "check-upgrade"]), (Some(2), "No database to check.\n".to_owned()));
    made(home.path());
    let (code, out) = program(home.path(), &["db", "check-upgrade"]);
    assert_eq!(code, Some(0));
    assert!(out.ends_with("  every table kept its rows: yes\n"), "{out}");
    assert_eq!(program(home.path(), &["db", "nonsense"]).0, Some(1));
}

/// The program asked of every person's database, over `install`'s home, with `key_file` as the install's key file.
fn every_persons(install: &Install, key_file: Option<&Path>) -> Option<i32> {
    let to = install.home.path().join("snapshots");
    let mut command = Command::new(env!("CARGO_BIN_EXE_mailmind-server"));
    command
        .args(["db", "snapshot", "--all-people", "--to", to.to_str().unwrap()])
        .env("MAILMIND_HOME", install.home.path())
        .env_remove("MAILMIND_INSTALL_KEY_FILE")
        .env_remove("MAILMIND_DB_KEY");
    if let Some(key_file) = key_file {
        command.env("MAILMIND_INSTALL_KEY_FILE", key_file);
    }
    command.output().unwrap().status.code()
}

#[test]
fn the_program_says_2_only_for_no_ones_database_and_1_when_it_couldn_t_look() {
    // backup.sh takes 2 as no one's database yet: what stops it from looking is never 2.
    let empty = Install::new();
    assert_eq!(every_persons(&empty, Some(&empty.key_file)), Some(2));
    assert_eq!(every_persons(&empty, None), Some(1));
    assert_eq!(every_persons(&empty, Some(&empty.home.path().join("no-such-key"))), Some(1));
    let install = Install::new();
    install.person(ADA, ADA_KEY);
    assert_eq!(every_persons(&install, Some(&install.key_file)), Some(0));
    assert_eq!(every_persons(&install, None), Some(1));
}

/// The rows of `muted` in the database at `path`, opened with `key`.
fn muted(path: &Path, key: &str) -> Result<i64, mm_kernel::errors::Fault> {
    let database = Database::new(path.to_path_buf(), DbKey::from_hex(key).unwrap(), Arc::new(Open));
    database.read(|c| c.query_row("SELECT count(*) FROM muted", [], |r| r.get(0)))
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn it_snapshots_the_data_directorys_database_into_the_folder_named() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let to = home.path().join("snapshots");
    let to_text = to.to_str().unwrap();
    let environment =
        Environment::from_pairs([("MAILMIND_HOME", home.path().to_str().unwrap()), ("MAILMIND_DB_KEY", KEY)]);
    for _ in 0..2 {
        // A second night's replaces the first's.
        let (verdict, report) = checked(&["snapshot", "--to", to_text], &environment, Arc::new(Empty::default()));
        assert_eq!(verdict, Ok(Verdict::Passed), "{report}");
        assert!(report.starts_with("A snapshot of the database was taken and checked: "), "{report}");
        assert!(!report.contains(home.path().to_str().unwrap()) && !report.contains("t1"), "{report}");
    }
    let names: Vec<String> =
        fs::read_dir(&to).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, vec!["mailmind.db".to_owned()]);
    let snapshot = to.join("mailmind.db");
    // It opens with the database's key, and holds what the database holds.
    assert_eq!(muted(&snapshot, KEY), Ok(1));
    assert_eq!(muted(&snapshot, KEY), muted(&home.path().join("mailmind.db"), KEY));
    assert!(muted(&snapshot, &"a1".repeat(32)).is_err());
    #[cfg(unix)]
    assert_eq!((mode(&snapshot), mode(&to)), (0o600, 0o700));
}

#[test]
fn a_snapshot_left_unfinished_is_taken_away_and_a_failed_one_keeps_the_one_before() {
    let home = tempfile::tempdir().unwrap();
    made(home.path());
    let to = home.path().join("snapshots");
    fs::create_dir(&to).unwrap();
    fs::write(to.join("mailmind.db.part"), b"left by a run that stopped").unwrap();
    fs::write(to.join("mailmind.db"), b"last night's").unwrap();
    let to_text = to.to_str().unwrap();
    // The wrong key: the copy can't be taken.
    let wrong = "a1".repeat(32);
    let environment = Environment::from_pairs([
        ("MAILMIND_HOME", home.path().to_str().unwrap()),
        ("MAILMIND_DB_KEY", wrong.as_str()),
    ]);
    let (verdict, report) = checked(&["snapshot", "--to", to_text], &environment, Arc::new(Empty::default()));
    assert_eq!(verdict, Ok(Verdict::Problem), "{report}");
    assert!(report.contains("any snapshot before it is kept"), "{report}");
    assert_eq!(fs::read(to.join("mailmind.db")).unwrap(), b"last night's");
    assert!(!to.join("mailmind.db.part").exists());
}

#[test]
fn with_no_database_there_is_nothing_to_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let to = home.path().join("snapshots");
    let environment =
        Environment::from_pairs([("MAILMIND_HOME", home.path().to_str().unwrap()), ("MAILMIND_DB_KEY", KEY)]);
    let (verdict, report) =
        checked(&["snapshot", "--to", to.to_str().unwrap()], &environment, Arc::new(Empty::default()));
    assert_eq!((verdict, report.as_str()), (Ok(Verdict::CannotRun), "No database to work on."));
    assert!(!to.exists());
}

/// Fictional ids, as a person's folder is named, and the keys to their databases.
const ADA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const BEA: &str = "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b";
const ADA_KEY: &str = "1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d";
const BEA_KEY: &str = "2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e";

/// A webmail install in a temp directory: its install key's file, and the people made in it.
struct Install {
    home: tempfile::TempDir,
    key_file: PathBuf,
}

impl Install {
    fn new() -> Install {
        let home = tempfile::tempdir().unwrap();
        let key_file = home.path().join("install-key");
        fs::write(&key_file, format!("{}\n", "7c".repeat(32))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&key_file, fs::Permissions::from_mode(0o400)).unwrap();
        }
        Install { home, key_file }
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.home.path().join("people").join(id)
    }

    /// `id`'s folder, their database key sealed for them, and their database made with it, holding a muted thread.
    fn person(&self, id: &str, key: &str) {
        let folder = self.folder(id);
        fs::create_dir_all(&folder).unwrap();
        let sealed =
            SealedKeychain::open_for(&self.key_file, &folder.join("sealed"), id.as_bytes(), Arc::new(Open)).unwrap();
        sealed.put("database-key", &Secret::new(key.to_owned())).unwrap();
        let database = Database::new(folder.join("mailmind.db"), DbKey::from_hex(key).unwrap(), Arc::new(Open));
        database.ready(&Frozen).unwrap();
        database
            .write(|c| {
                c.execute(
                    "INSERT INTO muted(account, thread_id, muted_at) VALUES ('ada@example.test', 't1', 'now')",
                    [],
                )
            })
            .unwrap();
    }

    fn environment(&self) -> Environment {
        Environment::from_pairs([
            ("MAILMIND_HOME", self.home.path().to_str().unwrap()),
            ("MAILMIND_INSTALL_KEY_FILE", self.key_file.to_str().unwrap()),
        ])
    }

    /// Nothing personal said: no id, no path, nothing the databases hold.
    fn says_nothing_personal(&self, report: &str) {
        for personal in [ADA, BEA, self.home.path().to_str().unwrap(), "t1", "example.test"] {
            assert!(!report.contains(personal), "{report}");
        }
    }
}

#[test]
fn it_snapshots_every_persons_database_each_with_their_own_key() {
    let install = Install::new();
    install.person(ADA, ADA_KEY);
    install.person(BEA, BEA_KEY);
    let to = install.home.path().join("snapshots");
    fs::create_dir(&to).unwrap();
    // A snapshot of a person whose folder went, and a file that is no person's snapshot.
    let gone = "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    fs::write(to.join(format!("{gone}.db")), b"old").unwrap();
    fs::write(to.join("notes.txt"), b"kept").unwrap();
    let keychain = Arc::new(Empty::default());
    let (verdict, report) =
        checked(&["snapshot", "--to", to.to_str().unwrap(), "--all-people"], &install.environment(), keychain.clone());
    assert_eq!(verdict, Ok(Verdict::Passed), "{report}");
    assert!(report.contains("Person 1 of 2:\n  A snapshot of the database was taken and checked: "), "{report}");
    assert!(report.contains("Person 2 of 2:\n  A snapshot"), "{report}");
    assert!(report.contains("1 snapshots of people with no database now were taken away."), "{report}");
    assert!(report.ends_with("2 people: 2 done, 0 not."), "{report}");
    install.says_nothing_personal(&report);
    assert_eq!(muted(&to.join(format!("{ADA}.db")), ADA_KEY), Ok(1));
    assert_eq!(muted(&to.join(format!("{BEA}.db")), BEA_KEY), Ok(1));
    // Each is keyed as its person's database is, and no other's key opens it.
    assert!(muted(&to.join(format!("{ADA}.db")), BEA_KEY).is_err());
    assert!(!to.join(format!("{gone}.db")).exists() && to.join("notes.txt").exists());
    assert!(!keychain.asked.load(Ordering::SeqCst));
}

#[test]
fn it_checks_compacts_and_rethreads_every_persons_database_but_those_removed() {
    let install = Install::new();
    install.person(ADA, ADA_KEY);
    install.person(BEA, BEA_KEY);
    let removed = "0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d";
    install.person(removed, &"3f".repeat(32));
    fs::write(install.folder(removed).join("removed"), b"").unwrap();
    for command in ["check-upgrade", "compact", "rethread"] {
        let (verdict, report) = checked(&[command, "--all-people"], &install.environment(), Arc::new(Empty::default()));
        assert_eq!(verdict, Ok(Verdict::Passed), "{command}: {report}");
        assert!(
            report.starts_with("1 removed people's databases were left as they are.\nPerson 1 of 2:\n  "),
            "{report}"
        );
        assert!(report.contains("\nPerson 2 of 2:\n  "), "{report}");
        assert!(report.ends_with("2 people: 2 done, 0 not."), "{report}");
        install.says_nothing_personal(&report);
        assert!(!report.contains(removed), "{report}");
    }
    assert_eq!(muted(&install.folder(ADA).join("mailmind.db"), ADA_KEY), Ok(1));
}

#[test]
fn a_person_whose_key_cant_be_found_is_one_not_done_and_nothing_is_made_for_them() {
    let install = Install::new();
    install.person(ADA, ADA_KEY);
    install.person(BEA, BEA_KEY);
    fs::remove_dir_all(install.folder(BEA).join("sealed")).unwrap();
    let (verdict, report) =
        checked(&["check-upgrade", "--all-people"], &install.environment(), Arc::new(Empty::default()));
    assert_eq!(verdict, Ok(Verdict::Problem), "{report}");
    assert!(
        report.contains(
            "Person 2 of 2:\n  Their database wasn't opened: their database key isn't in their sealed items."
        ),
        "{report}"
    );
    assert!(report.ends_with("2 people: 1 done, 1 not."), "{report}");
    install.says_nothing_personal(&report);
    assert!(!install.folder(BEA).join("sealed").exists());
}

#[test]
fn every_person_needs_the_install_key_and_someone_to_work_on() {
    let install = Install::new();
    install.person(ADA, ADA_KEY);
    let no_key = Environment::from_pairs([("MAILMIND_HOME", install.home.path().to_str().unwrap())]);
    let (verdict, _) = checked(&["compact", "--all-people"], &no_key, Arc::new(Empty::default()));
    assert!(verdict.unwrap_err().contains("MAILMIND_INSTALL_KEY_FILE"));
    let empty = Install::new();
    let (verdict, report) = checked(&["compact", "--all-people"], &empty.environment(), Arc::new(Empty::default()));
    assert_eq!((verdict, report.as_str()), (Ok(Verdict::CannotRun), "No person's database to work on."));
}

#[test]
fn with_no_one_left_a_gone_persons_snapshot_is_still_taken_away() {
    let install = Install::new();
    let to = install.home.path().join("snapshots");
    fs::create_dir(&to).unwrap();
    let gone = "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    fs::write(to.join(format!("{gone}.db")), b"old").unwrap();
    fs::write(to.join("notes.txt"), b"kept").unwrap();
    let (verdict, report) = checked(
        &["snapshot", "--to", to.to_str().unwrap(), "--all-people"],
        &install.environment(),
        Arc::new(Empty::default()),
    );
    assert_eq!(
        (verdict, report.as_str()),
        (
            Ok(Verdict::CannotRun),
            "1 snapshots of people with no database now were taken away.\nNo person's database to work on."
        )
    );
    assert!(!to.join(format!("{gone}.db")).exists() && to.join("notes.txt").exists());
}

#[test]
fn the_program_snapshots_and_exits_with_the_verdict() {
    let home = tempfile::tempdir().unwrap();
    let to = home.path().join("snapshots");
    let to = to.to_str().unwrap();
    assert_eq!(
        program(home.path(), &["db", "snapshot", "--to", to]),
        (Some(2), "No database to work on.\n".to_owned())
    );
    made(home.path());
    let (code, out) = program(home.path(), &["db", "snapshot", "--to", to]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.starts_with("A snapshot of the database was taken and checked: "), "{out}");
    assert_eq!(program(home.path(), &["db", "snapshot"]).0, Some(1));
    // A folder that can't be made is a snapshot not taken (1), never nothing to work on (2).
    let file = home.path().join("a-file");
    fs::write(&file, b"not a folder").unwrap();
    let under_a_file = file.join("snapshots");
    let (code, out) = program(home.path(), &["db", "snapshot", "--to", under_a_file.to_str().unwrap()]);
    assert_eq!((code, out.as_str()), (Some(1), "The folder for the snapshots couldn't be made.\n"));
}
