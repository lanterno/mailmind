//! What a GentleMail account's connection keeps between starts (migration 53), under the account's address: the number
//! it gives each message the service names (`gentlemail_uids`), which the stored copies carry as their UID, and the
//! message each Message-ID it has seen belongs to (`gentlemail_replies`, by the ID's SHA-256), so a reply names the
//! message it answers. A number once given is never given again to another message of the account.
//!
//! Before migration 53 the connection kept both in a plain SQLite file of its own, one for each account; `import`
//! carries one such file over once and deletes it.

use std::fs;
use std::path::Path;

use mm_kernel::errors::Fault;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::db::Database;

const TRIPPED: Fault = Fault::new("Tripped");
const STORAGE: Fault = Fault::new("StorageError");

/// A message the service listed: its id there, and the Message-ID's SHA-256 if it has one.
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    pub id: &'a str,
    pub digest: Option<&'a [u8]>,
}

/// The number of each message in `listed` for `account`, in the same order: the one it was given before, or the next
/// after the account's highest. Each Message-ID's message is remembered as it is first seen. One write block.
pub fn number(database: &Database, account: &str, listed: &[Listed<'_>]) -> Result<Vec<u32>, Fault> {
    database.write(|c| {
        let mut numbers = Vec::with_capacity(listed.len());
        for message in listed {
            numbers.push(number_one(c, account, message.id)?);
            if let Some(digest) = message.digest {
                c.execute(
                    "INSERT OR IGNORE INTO gentlemail_replies(account, header_digest, remote_id) VALUES (?1, ?2, ?3)",
                    params![account, digest, message.id],
                )?;
            }
        }
        Ok(numbers)
    })
}

/// Read status kept on this installation when an older mailbox API or a read-only key cannot organize mail.
pub fn local_read(database: &Database, account: &str) -> Result<std::collections::BTreeMap<u32, bool>, Fault> {
    database.read(|c| {
        let mut query =
            c.prepare("SELECT uid, local_read FROM gentlemail_uids WHERE account=?1 AND local_read IS NOT NULL")?;
        query.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    })
}

pub fn remember_read(database: &Database, account: &str, id: &str, read: Option<bool>) -> Result<(), Fault> {
    database.write(|c| {
        c.execute(
            "UPDATE gentlemail_uids SET local_read=?1 WHERE account=?2 AND message=?3",
            params![read, account, id],
        )?;
        Ok(())
    })
}

fn number_one(c: &Connection, account: &str, id: &str) -> rusqlite::Result<u32> {
    let given = c
        .query_row("SELECT uid FROM gentlemail_uids WHERE account = ?1 AND message = ?2", params![account, id], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(uid) = given {
        return Ok(uid);
    }
    let uid: u32 =
        c.query_row("SELECT coalesce(max(uid), 0) + 1 FROM gentlemail_uids WHERE account = ?1", [account], |r| {
            r.get(0)
        })?;
    c.execute("INSERT INTO gentlemail_uids(account, uid, message) VALUES (?1, ?2, ?3)", params![account, uid, id])?;
    Ok(uid)
}

/// The service's id of the message whose Message-ID has the SHA-256 `digest`, if `account`'s connection has seen it.
pub fn answered(database: &Database, account: &str, digest: &[u8]) -> Result<Option<String>, Fault> {
    database.read(|c| {
        c.query_row(
            "SELECT remote_id FROM gentlemail_replies WHERE account = ?1 AND header_digest = ?2",
            params![account, digest],
            |r| r.get(0),
        )
        .optional()
    })
}

/// What `import` did with the file it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Imported {
    /// There was none.
    Nothing,
    /// Its numbers and its Message-IDs went into the database, and it was deleted.
    Carried { uids: usize, replies: usize },
}

/// The plain SQLite file an account's connection kept before migration 53, at `file`, carried into the database under
/// `account` and then deleted with its journal. A number or a Message-ID the database has already for the account is
/// kept as it is. A file that can't be read is left where it is, and nothing is written.
pub fn import(database: &Database, account: &str, file: &Path) -> Result<Imported, Fault> {
    let outside = database.outside();
    outside.open(file).map_err(|_| TRIPPED)?;
    if !file.exists() {
        return Ok(Imported::Nothing);
    }
    let (uids, replies) = read_old(file).map_err(|_| STORAGE)?;
    database.write(|c| {
        for (uid, message) in &uids {
            c.execute(
                "INSERT OR IGNORE INTO gentlemail_uids(account, uid, message) VALUES (?1, ?2, ?3)",
                params![account, uid, message],
            )?;
        }
        for (digest, remote) in &replies {
            c.execute(
                "INSERT OR IGNORE INTO gentlemail_replies(account, header_digest, remote_id) VALUES (?1, ?2, ?3)",
                params![account, digest, remote],
            )?;
        }
        Ok(())
    })?;
    let journals = ["-journal", "-wal", "-shm"].map(|suffix| crate::migrate::beside(file, suffix));
    for each in std::iter::once(file.to_path_buf()).chain(journals) {
        if outside.open(&each).is_ok() && each.exists() {
            fs::remove_file(&each).map_err(|_| STORAGE)?;
        }
    }
    Ok(Imported::Carried { uids: uids.len(), replies: replies.len() })
}

type Old = (Vec<(i64, String)>, Vec<(Vec<u8>, String)>);

/// What the old file holds: each number with its message, and each Message-ID's digest with its message. A table it
/// never made reads as empty.
fn read_old(file: &Path) -> rusqlite::Result<Old> {
    let c = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let has = |table: &str| -> rusqlite::Result<bool> {
        c.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |r| {
            r.get::<_, i64>(0)
        })
        .map(|n| n > 0)
    };
    let mut uids = Vec::new();
    if has("uids")? {
        let mut statement = c.prepare("SELECT uid, message FROM uids ORDER BY uid")?;
        for row in statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            uids.push(row?);
        }
    }
    let mut replies = Vec::new();
    if has("replies")? {
        let mut statement = c.prepare("SELECT header_digest, remote_id FROM replies")?;
        for row in statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            replies.push(row?);
        }
    }
    Ok((uids, replies))
}
