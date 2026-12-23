//! A folder renamed or deleted on the server, as the store follows it (`mm_mailbox::folder_changes::FolderStore`).

use mm_kernel::errors::Fault;
use mm_mailbox::folder_change::moved;
use mm_mailbox::folder_changes::FolderStore;
use rusqlite::{Connection, OptionalExtension, params};

use crate::db::Database;
use crate::mailbox_sync::delete_message;

/// The names an account's folders go by here: its mail's, those a sync has read, and those a change found its message
/// in or takes it to.
const NAMES: &str = "SELECT folder FROM messages WHERE account=?1 UNION SELECT folder FROM sync_state WHERE account=?1 \
                     UNION SELECT src_folder FROM mail_commands WHERE account=?1 \
                     UNION SELECT dest FROM mail_commands WHERE account=?1 AND dest IS NOT NULL";

/// Everything that names a folder, ?2, given its new name, ?3, where it is the account ?1's.
const RENAMES: [&str; 8] = [
    "UPDATE messages SET folder=?3 WHERE account=?1 AND folder=?2",
    "UPDATE sync_state SET folder=?3 WHERE account=?1 AND folder=?2",
    "UPDATE tasks SET folder=?3 WHERE account=?1 AND folder=?2",
    "UPDATE program_changes SET folder=?3 WHERE account=?1 AND folder=?2",
    "UPDATE OR REPLACE snoozes SET folder=?3 \
     WHERE folder=?2 AND message_key IN (SELECT key FROM message_identity WHERE account=?1)",
    "UPDATE mail_commands SET src_folder=?3 WHERE account=?1 AND src_folder=?2",
    "UPDATE mail_commands SET dest=?3 WHERE account=?1 AND dest=?2",
    // Where a change that landed says its message is (`Command::landed`).
    "UPDATE mail_commands SET outcome=json_set(outcome, '$.copy.folder', ?3) \
     WHERE account=?1 AND json_extract(outcome, '$.copy.folder')=?2",
];

/// Where an undo entry names a message of the account ?1's in the folder ?2, as a snooze's and a mute's do, by its key
/// and its folder: `[key, folder]`.
const UNDOES: &str = "SELECT u.id, t.fullkey FROM undo_entries u, \
                      json_tree(CASE WHEN json_valid(u.entry) THEN u.entry END) t \
                      JOIN message_identity i ON i.key=json_extract(u.entry, t.path || '[0]') \
                      WHERE i.account=?1 AND t.atom=?2";

impl FolderStore for Database {
    fn rename_folder(
        &self,
        account: &str,
        old: &str,
        new: &str,
        delimiter: Option<&str>,
        now: i64,
    ) -> Result<(), Fault> {
        self.write(|c| {
            let names: Vec<String> = c.prepare(NAMES)?.query_map([account], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for name in names {
                let Some(renamed) = moved(&name, old, new, delimiter) else { continue };
                forget(c, account, &renamed, now)?;
                for rename in RENAMES {
                    c.execute(rename, [account, &name, &renamed])?;
                }
                let undoes: Vec<(i64, String)> = c
                    .prepare(UNDOES)?
                    .query_map([account, &name], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                for (id, place) in undoes {
                    let sql = "UPDATE undo_entries SET entry=json_set(entry, ?2, ?3) WHERE id=?1";
                    c.execute(sql, params![id, place, renamed])?;
                }
            }
            Ok(())
        })
    }

    fn forget_folder(&self, account: &str, folder: &str, now: i64) -> Result<(), Fault> {
        self.write(|c| forget(c, account, folder, now).map(|_| ()))
    }
}

/// Delete `folder`'s rows of `account`, whatever they wait for, and its sync state: a folder deleted, here or by another
/// client. How many rows went.
pub(crate) fn forget(c: &Connection, account: &str, folder: &str, now: i64) -> rusqlite::Result<usize> {
    let pks: Vec<i64> = c
        .prepare_cached("SELECT pk FROM messages WHERE account=? AND folder=?")?
        .query_map(params![account, folder], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for pk in &pks {
        delete_message(c, *pk, now)?;
    }
    c.execute("DELETE FROM sync_state WHERE account=? AND folder=?", params![account, folder])?;
    Ok(pks.len())
}

/// The UIDVALIDITY that `folder`'s rows are numbered under: as a sync last read it, or before one had, as the first
/// move there left a message.
pub(crate) fn numbering(c: &Connection, account: &str, folder: &str) -> rusqlite::Result<Option<u32>> {
    let known = c
        .prepare_cached("SELECT uidvalidity FROM sync_state WHERE account=? AND folder=?")?
        .query_row([account, folder], |r| r.get(0))
        .optional()?;
    Ok(known.flatten())
}
