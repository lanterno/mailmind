//! `mailmind-server db COMMAND [--db PATH | --all-people]`: what a person asks of the database by hand.
//!
//! - `check-upgrade`: what the next start's migrations would do to it, tried on a copy (`mm_store::upgrade_check`).
//! - `compact`: give back the room deleted mail left in the file (`mm_store::maintenance::compact`).
//! - `rethread`: regroup every stored copy into conversations (`mm_store::maintenance::rethread`).
//! - `snapshot --to DIR`: a checked copy of it, taken while the server runs (`mm_store::backup::snapshot`), as
//!   `DIR/mailmind.db`. It is written as `.db.part` and renamed only once it is whole and checked, so `DIR` never holds
//!   a snapshot that looks whole and isn't; one that fails leaves the one before it as it was.
//!
//! The database is the data directory's (MAILMIND_HOME), unless `--db` names another, and its key MAILMIND_DB_KEY's,
//! or the Keychain's, as the server reads it; none is ever made.
//!
//! `--all-people` asks it of every webmail person's database in turn (`people/<id>/mailmind.db`), each opened with
//! their own key, found in their sealed items under the key derived from the install's (MAILMIND_INSTALL_KEY_FILE),
//! as their App finds it. Those removed are left as they are, but a snapshot is taken of them too, since their folder
//! stays until its retention ends: each person's goes to `DIR/<id>.db`, and a snapshot there of an id with no database
//! now is taken away, so `DIR` holds this install's people alone.
//!
//! Each prints only table names, counts, sizes and verdicts, never a person's id or a path, and exits 0 when it did
//! what was asked (for every person), 1 when it couldn't (for any) or couldn't start (its settings, its seams, the
//! install's key file), and 2 only when there was nothing to work on: a backup takes 2 as no one's database yet, so
//! what stopped it from looking is never said as 2.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mm_store::Database;
use mm_store::backup;
use mm_store::maintenance;
use mm_store::upgrade_check::{self, Verdict};

use crate::app::Seams;
use crate::environment::Environment;
use crate::people::{self, PersonId};

const USAGE: &str = "usage: mailmind-server db check-upgrade|compact|rethread [--db PATH | --all-people], or \
                     mailmind-server db snapshot --to DIR [--db PATH | --all-people]";
const COMMANDS: [&str; 4] = ["check-upgrade", "compact", "rethread", "snapshot"];
/// What `--all-people` needs and may not have.
const NO_INSTALL_KEY: &str =
    "--all-people needs MAILMIND_INSTALL_KEY_FILE: each person's database key is sealed under the install's";
/// The name the single database's snapshot is given in the folder.
const SNAPSHOT: &str = "mailmind";
/// What a snapshot is written as until it is whole and checked.
const PART: &str = ".db.part";

/// `mailmind-server db …` as the process runs it: `args` are what follow `db`.
pub fn main(args: &[String]) -> ExitCode {
    let mut out = |line: &str| {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
    };
    let environment = Environment::of_process();
    let seams = match environment.settings().and_then(|settings| crate::real::seams_for(&environment, &settings)) {
        Ok(seams) => seams,
        Err(said) => {
            eprintln!("mailmind-server: {said}");
            return ExitCode::from(Verdict::Problem.code());
        }
    };
    match run(args, &environment, &seams, &mut out) {
        Ok(verdict) => ExitCode::from(verdict.code()),
        Err(said) => {
            eprintln!("mailmind-server: {said}");
            ExitCode::from(Verdict::Problem.code())
        }
    }
}

/// Which databases a command is asked of.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Which {
    /// The data directory's.
    Here,
    /// The one `--db` names.
    Named(PathBuf),
    /// Every webmail person's.
    AllPeople,
}

/// A command as asked: what, of which databases, and for a snapshot, the folder it goes to.
#[derive(Debug)]
struct Asked<'a> {
    command: &'a str,
    which: Which,
    to: Option<PathBuf>,
}

/// `args` read as a command, or None for what isn't one.
fn asked(args: &[String]) -> Option<Asked<'_>> {
    let (command, mut rest) = args.split_first()?;
    let command = command.as_str();
    if !COMMANDS.contains(&command) {
        return None;
    }
    let mut asked = Asked { command, which: Which::Here, to: None };
    while let Some((flag, after)) = rest.split_first() {
        rest = after;
        match flag.as_str() {
            "--all-people" if asked.which == Which::Here => asked.which = Which::AllPeople,
            "--db" if asked.which == Which::Here => {
                let (path, after) = rest.split_first()?;
                rest = after;
                asked.which = Which::Named(PathBuf::from(path));
            }
            "--to" if command == "snapshot" && asked.to.is_none() => {
                let (folder, after) = rest.split_first()?;
                rest = after;
                asked.to = Some(PathBuf::from(folder));
            }
            _ => return None,
        }
    }
    (command != "snapshot" || asked.to.is_some()).then_some(asked)
}

/// Run `db` with `args` over `environment` and `seams`, its report said through `say`. What stops it before it can
/// check anything is the error.
pub fn run(
    args: &[String],
    environment: &Environment,
    seams: &Seams,
    say: &mut dyn FnMut(&str),
) -> Result<Verdict, String> {
    let asked = asked(args).ok_or(USAGE)?;
    let path = match &asked.which {
        Which::AllPeople => return every_person(&asked, environment, seams, say),
        Which::Here => environment.settings()?.db(),
        Which::Named(path) => path.clone(),
    };
    // Before the key is looked for: with no database, there is nothing to open.
    if seams.outside.open(&path).is_err() || !path.is_file() {
        say(if asked.command == "check-upgrade" { "No database to check." } else { "No database to work on." });
        return Ok(Verdict::CannotRun);
    }
    let key = crate::database_version::existing_key(environment, seams)?;
    let database = Database::new(path, key, seams.outside.clone());
    Ok(command(&asked, &database, SNAPSHOT, &*seams.clock, say))
}

/// `asked`'s command run on `database`; a snapshot of it is named `stem` in `asked`'s folder.
fn command(
    asked: &Asked<'_>,
    database: &Database,
    stem: &str,
    clock: &dyn mm_kernel::seams::Clock,
    say: &mut dyn FnMut(&str),
) -> Verdict {
    match (asked.command, &asked.to) {
        ("compact", _) => maintenance::compact(database, say),
        ("rethread", _) => maintenance::rethread(database, say),
        ("snapshot", Some(folder)) => snapshot(database, folder, stem, say),
        _ => upgrade_check::check_upgrade(database, clock, say),
    }
}

/// A snapshot of `database` as `folder/stem.db`: written as `stem.db.part`, which an earlier run that stopped may have
/// left and is taken away first, and renamed once it is whole and checked. The folder is made, readable by its owner
/// alone, if there is none; one that can't be made is a snapshot not taken (1), never nothing to work on (2).
fn snapshot(database: &Database, folder: &Path, stem: &str, say: &mut dyn FnMut(&str)) -> Verdict {
    if crate::sealed_keychain::make_private_folder(folder).is_err() {
        say("The folder for the snapshots couldn't be made.");
        return Verdict::Problem;
    }
    let part = folder.join(format!("{stem}{PART}"));
    let _ = std::fs::remove_file(&part);
    let taken = backup::snapshot(database, &part)
        .ok()
        .and_then(|size| std::fs::rename(&part, folder.join(format!("{stem}.db"))).ok().map(|()| size));
    match taken {
        Some(size) => {
            say(&format!("A snapshot of the database was taken and checked: {}.", megabytes(size)));
            Verdict::Passed
        }
        None => {
            let _ = std::fs::remove_file(&part);
            say("The database's snapshot couldn't be taken, or didn't pass its check: any snapshot before it is kept.");
            Verdict::Problem
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// `asked`'s command run on each webmail person's database in turn, each with their own key. A person is named by
/// their place in the list alone.
fn every_person(
    asked: &Asked<'_>,
    environment: &Environment,
    seams: &Seams,
    say: &mut dyn FnMut(&str),
) -> Result<Verdict, String> {
    let key_file = environment.install_key_file()?.ok_or(NO_INSTALL_KEY)?;
    let root = environment.settings()?.home.join(people::FOLDER);
    let snapshots = asked.command == "snapshot";
    let (mut with_database, mut removed) = (Vec::new(), 0usize);
    for id in people::ids_in(&root) {
        let folder = root.join(id.expose());
        let database = folder.join("mailmind.db");
        if seams.outside.open(&database).is_err() || !database.is_file() {
            continue;
        }
        if !snapshots && folder.join(people::REMOVED).symlink_metadata().is_ok() {
            removed += 1;
            continue;
        }
        with_database.push((id, folder, database));
    }
    if removed > 0 {
        say(&format!("{removed} removed people's databases were left as they are."));
    }
    if with_database.is_empty() {
        // The snapshots of people gone go even when no one is left.
        if let (true, Some(folder)) = (snapshots, &asked.to) {
            say_taken_away(take_away_others(folder, &[]), say);
        }
        say("No person's database to work on.");
        return Ok(Verdict::CannotRun);
    }
    let total = with_database.len();
    let mut failed = 0usize;
    for (n, (id, folder, path)) in with_database.iter().enumerate() {
        say(&format!("Person {} of {total}:", n + 1));
        let mut indented = |line: &str| say(&format!("  {line}"));
        let key = crate::database_version::existing_person_key(&key_file, folder, id, seams.outside.clone());
        let verdict = match key {
            Ok(key) => {
                let database = Database::new(path.clone(), key, seams.outside.clone());
                command(asked, &database, id.expose(), &*seams.clock, &mut indented)
            }
            Err(said) => {
                indented(&format!("Their database wasn't opened: {said}."));
                Verdict::CannotRun
            }
        };
        if verdict != Verdict::Passed {
            failed += 1;
        }
    }
    if let (true, Some(folder)) = (snapshots, &asked.to) {
        let kept: Vec<&PersonId> = with_database.iter().map(|(id, _, _)| id).collect();
        say_taken_away(take_away_others(folder, &kept), say);
    }
    say(&format!("{total} people: {} done, {failed} not.", total - failed));
    Ok(if failed == 0 { Verdict::Passed } else { Verdict::Problem })
}

fn say_taken_away(gone: usize, say: &mut dyn FnMut(&str)) {
    if gone > 0 {
        say(&format!("{gone} snapshots of people with no database now were taken away."));
    }
}

/// Take away every person's snapshot in `folder` (`<id>.db` and `<id>.db.part`) but those of `kept`: how many went.
/// Nothing else there is touched.
fn take_away_others(folder: &Path, kept: &[&PersonId]) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let mut gone = 0;
    for entry in entries.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Some(stem) = name.strip_suffix(PART).or_else(|| name.strip_suffix(".db")) else { continue };
        let Some(id) = PersonId::parse(stem) else { continue };
        if !kept.contains(&&id) && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            gone += usize::from(std::fs::remove_file(entry.path()).is_ok());
        }
    }
    gone
}
