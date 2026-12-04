//! What a person asks of the database by hand, with MailMind's server stopped or running: `mailmind-server db
//! compact` gives back the room deleted mail left in the file, and `mailmind-server db rethread` regroups every
//! stored copy into conversations from what each names. Each reports through `say` in counts and sizes only, never
//! an address or a subject, and answers with `upgrade_check`'s verdict: done, couldn't, or nothing to work on.

use rusqlite::ErrorCode;

use crate::db::Database;
use crate::schema::VERSION;
use crate::upgrade_check::Verdict;

/// Whether `database` is one this MailMind may change, said through `say` when it isn't: there, and at this
/// version. An older one is the next start's to upgrade, behind its backup, and a newer one isn't this build's.
fn ours(database: &Database, say: &mut dyn FnMut(&str)) -> Option<Verdict> {
    match database.version() {
        Ok(Some(version)) if version == VERSION => None,
        Ok(Some(version)) => {
            say(&format!(
                "The database is at version {version}, and this MailMind's is {VERSION}: start MailMind once, then \
                 try again. Nothing changed."
            ));
            Some(Verdict::CannotRun)
        }
        Ok(None) => {
            say("No database to work on.");
            Some(Verdict::CannotRun)
        }
        Err(fault) => {
            say(&format!("The database couldn't be opened ({}). Nothing changed.", fault.class));
            Some(Verdict::CannotRun)
        }
    }
}

fn megabytes(bytes: i64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// Rewrite the database file without the pages deleted mail left free (`VACUUM`), and empty its write-ahead log.
/// SQLite builds the new file beside the old and swaps them in one step, so a full disk or a MailMind that is
/// writing leaves the database as it was.
pub fn compact(database: &Database, say: &mut dyn FnMut(&str)) -> Verdict {
    if let Some(verdict) = ours(database, say) {
        return verdict;
    }
    let size = |c: &rusqlite::Connection| -> rusqlite::Result<(i64, i64)> {
        // SQLCipher answers page_size as text.
        let page: i64 = c.query_row("SELECT CAST(page_size AS INTEGER) FROM pragma_page_size", [], |r| r.get(0))?;
        let pages: i64 = c.query_row("SELECT page_count FROM pragma_page_count", [], |r| r.get(0))?;
        let free: i64 = c.query_row("SELECT freelist_count FROM pragma_freelist_count", [], |r| r.get(0))?;
        Ok((pages * page, free * page))
    };
    let mut why = None;
    let done = database.read(|c| {
        let (before, free) = size(c)?;
        let swept =
            c.execute_batch("VACUUM").and_then(|()| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())));
        if let Err(rusqlite::Error::SqliteFailure(failure, _)) = &swept {
            why = Some(failure.code);
        }
        swept?;
        Ok((before, free, size(c)?.0))
    });
    match (done, why) {
        (Ok((before, free, after)), _) => {
            say(&format!(
                "The database went from {} to {}: {} of it was free.",
                megabytes(before),
                megabytes(after),
                megabytes(free)
            ));
            Verdict::Passed
        }
        (Err(_), Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)) => {
            say("The database is in use. Stop MailMind and try again. Nothing changed.");
            Verdict::Problem
        }
        (Err(_), Some(ErrorCode::DiskFull)) => {
            say("The disk has no room for the new copy of the database. Nothing changed.");
            Verdict::Problem
        }
        (Err(fault), _) => {
            say(&format!("The database couldn't be compacted ({}). Nothing changed.", fault.class));
            Verdict::Problem
        }
    }
}

/// Regroup every account's stored copies into conversations, each account in one block: all of its copies move, or
/// none.
pub fn rethread(database: &Database, say: &mut dyn FnMut(&str)) -> Verdict {
    if let Some(verdict) = ours(database, say) {
        return verdict;
    }
    let accounts: Result<Vec<String>, _> = database.read(|c| {
        c.prepare("SELECT DISTINCT account FROM messages ORDER BY account")?.query_map([], |r| r.get(0))?.collect()
    });
    let Ok(accounts) = accounts else {
        say("The stored mail couldn't be read. Nothing changed.");
        return Verdict::Problem;
    };
    let (mut read, mut moved) = (0, 0);
    for (done, account) in accounts.iter().enumerate() {
        match database.write(|c| crate::mailbox_sync::regroup_account(c, account)) {
            Ok((copies, changed)) => {
                read += copies;
                moved += changed;
            }
            Err(fault) => {
                say(&format!(
                    "An account's mail couldn't be regrouped ({}): {done} of {} accounts were done, and the rest \
                     are as they were.",
                    fault.class,
                    accounts.len()
                ));
                return Verdict::Problem;
            }
        }
    }
    let whose = if accounts.len() == 1 { "account" } else { "accounts" };
    say(&format!("Regrouped {read} messages in {} {whose}: {moved} changed conversation.", accounts.len()));
    Verdict::Passed
}
