//! The database as the server reads it: a file `Database` doesn't make, opened through `Outside`, a keyed connection
//! for each block of work, so no connection outlives what it was for.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use mm_kernel::errors::Fault;
use mm_kernel::seams::Outside;
use rusqlite::{Connection, OpenFlags};

use crate::{DbKey, Store};

const TRIPPED: Fault = Fault::new("Tripped");
const STORAGE: Fault = Fault::new("StorageError");
const KEY: Fault = Fault::new("KeyDoesNotFit");

/// The database at a path, opened afresh for each block of work.
pub struct Database {
    path: PathBuf,
    key: DbKey,
    outside: Arc<dyn Outside>,
    turns: Turns,
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Database(..)")
    }
}

impl Database {
    pub fn new(path: PathBuf, key: DbKey, outside: Arc<dyn Outside>) -> Database {
        Database { path, key, outside, turns: Turns::default() }
    }

    /// Run `work` on a keyed connection to the database, which must already be there. What SQLite says goes nowhere
    /// but the fault's class: its messages name tables and columns, and a value could follow.
    pub fn read<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, Fault> {
        self.outside.open(&self.path).map_err(|_| TRIPPED)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.path, flags).map_err(|_| STORAGE)?;
        let store = Store::keyed(conn, &self.key, true).map_err(|refusal| match refusal {
            mm_kernel::Refusal::KeyDoesNotFit => KEY,
            _ => STORAGE,
        })?;
        work(&store.conn).map_err(|_| STORAGE)
    }

    /// The database's version (`PRAGMA user_version`, which each migration sets), or None when there is no database
    /// yet.
    pub fn version(&self) -> Result<Option<i64>, Fault> {
        self.outside.open(&self.path).map_err(|_| TRIPPED)?;
        if !self.path.exists() {
            return Ok(None);
        }
        self.read(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0))).map(Some)
    }

    /// The folder the database is in, the data directory: where what is made beside it goes (an export's archive).
    pub(crate) fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// The key it opens with, for a copy made with it (an export).
    pub(crate) fn key(&self) -> &DbKey {
        &self.key
    }

    /// Where it is, and what is asked before a file is opened: for making it, and upgrading it (`migrate`).
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub(crate) fn outside(&self) -> &dyn Outside {
        &*self.outside
    }

    /// Run `work` holding the database's one write lock: BEGIN IMMEDIATE, committed when `work` returns, rolled back
    /// when it fails. A refusal `work` decides on goes in its value, so what it read stays true until it has decided.
    /// Those asked for while another writes go in the order they were asked, so of two marks of a message the later
    /// is the one it keeps.
    pub fn write<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, Fault> {
        self.read(|c| {
            let _turn = self.turns.next();
            c.execute_batch("BEGIN IMMEDIATE")?;
            match work(c) {
                Ok(value) => c.execute_batch("COMMIT").map(|()| value),
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }
}

/// The turns of this process's writers. SQLite's own wait for the write lock looks for it again now and then, less often
/// the longer it has waited, so it lets in whoever came last.
#[derive(Default)]
struct Turns {
    now: Mutex<Counted>,
    ended: Condvar,
}

#[derive(Default)]
struct Counted {
    asked: u64,
    ended: u64,
}

/// A writer's turn, which ends as this is dropped.
struct Turn<'a>(&'a Turns);

impl Turns {
    /// Waits for every turn asked for before this one to end.
    fn next(&self) -> Turn<'_> {
        let mut now = self.held();
        let before = now.asked;
        now.asked += 1;
        while now.ended < before {
            now = self.ended.wait(now).unwrap_or_else(PoisonError::into_inner);
        }
        Turn(self)
    }

    fn held(&self) -> MutexGuard<'_, Counted> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.held().ended += 1;
        self.0.ended.notify_all();
    }
}
