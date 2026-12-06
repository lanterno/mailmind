//! `mailmind-server db COMMAND [--db PATH]`: what a person asks of the database by hand.
//!
//! - `check-upgrade`: what the next start's migrations would do to it, tried on a copy (`mm_store::upgrade_check`).
//! - `compact`: give back the room deleted mail left in the file (`mm_store::maintenance::compact`).
//! - `rethread`: regroup every stored copy into conversations (`mm_store::maintenance::rethread`).
//!
//! The database is the data directory's (MAILMIND_HOME), unless `--db` names another, and its key MAILMIND_DB_KEY's,
//! or the Keychain's, as the server reads it; none is ever made. Each prints only table names, counts, sizes and
//! verdicts, and exits 0 when it did what was asked, 1 when it couldn't, and 2 when there was nothing to work on.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use mm_store::Database;
use mm_store::maintenance;
use mm_store::upgrade_check::{self, Verdict};

use crate::app::Seams;
use crate::environment::Environment;

const USAGE: &str = "usage: mailmind-server db check-upgrade|compact|rethread [--db PATH]";
const COMMANDS: [&str; 3] = ["check-upgrade", "compact", "rethread"];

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
            return ExitCode::from(Verdict::CannotRun.code());
        }
    };
    match run(args, &environment, &seams, &mut out) {
        Ok(verdict) => ExitCode::from(verdict.code()),
        Err(said) => {
            eprintln!("mailmind-server: {said}");
            ExitCode::from(Verdict::CannotRun.code())
        }
    }
}

/// Run `db` with `args` over `environment` and `seams`, its report said through `say`. What stops it before it can
/// check anything is the error.
pub fn run(
    args: &[String],
    environment: &Environment,
    seams: &Seams,
    say: &mut dyn FnMut(&str),
) -> Result<Verdict, String> {
    let (command, path) = match args {
        [command] if COMMANDS.contains(&command.as_str()) => (command.as_str(), environment.settings()?.db()),
        [command, flag, path] if COMMANDS.contains(&command.as_str()) && flag == "--db" => {
            (command.as_str(), PathBuf::from(path))
        }
        _ => return Err(USAGE.into()),
    };
    // Before the key is looked for: with no database, there is nothing to open.
    if seams.outside.open(&path).is_err() || !path.is_file() {
        say(if command == "check-upgrade" { "No database to check." } else { "No database to work on." });
        return Ok(Verdict::CannotRun);
    }
    let key = crate::database_version::existing_key(environment, seams)?;
    let database = Database::new(path, key, seams.outside.clone());
    Ok(match command {
        "compact" => maintenance::compact(&database, say),
        "rethread" => maintenance::rethread(&database, say),
        _ => upgrade_check::check_upgrade(&database, &*seams.clock, say),
    })
}
