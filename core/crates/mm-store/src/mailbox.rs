//! What the Mailbox reads of the database (`mm_mailbox::ports::StoredMail`): its lists, and Attention's counts the
//! rail shows beside them.

use mm_kernel::errors::Fault;
use mm_mailbox::ports::{StoredMail, ViewCounts};
use rusqlite::{Connection, params_from_iter};

use crate::conditions::{READ_HERE, awaited, has_mail, not_muted, not_snoozed};
use crate::db::Database;
use crate::placeholders;

// The lists the page shows and a conversation; the digest.
mod bodies;
mod digest;
pub(crate) mod lists;
// A body kept as opening its message keeps one, which a sync keeps of an invite too.
pub(crate) use bodies::keep_body;

impl Database {
    /// (folder, unseen, total) of the account's stored mail, of each folder a sync has read and, unless
    /// `synced_only`, of every other folder holding a row too.
    fn folder_counts(&self, account: &str, synced_only: bool) -> Result<Vec<(String, Option<i64>, i64)>, Fault> {
        self.read(|c| {
            let mut counts: Vec<(String, Option<i64>, i64)> = c
                // Of the rows its list shows, so none on its way out, snoozed or muted, which the rail's count would
                // have beside a list without them.
                .prepare_cached(&format!(
                    "SELECT m.folder, SUM(m.seen=0) AS unseen, COUNT(*) AS total FROM messages m WHERE m.account=? \
                     AND m.pending_removal IS NULL AND {} AND {} GROUP BY m.folder",
                    not_snoozed("m"),
                    not_muted("m")
                ))?
                .query_map([account], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            let synced: Vec<String> = c
                .prepare_cached(&format!("SELECT folder FROM sync_state WHERE account=? AND {READ_HERE}"))?
                .query_map([account], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            if synced_only {
                counts.retain(|(f, _, _)| synced.contains(f));
            }
            for folder in synced {
                if !counts.iter().any(|(f, _, _)| *f == folder) {
                    counts.push((folder, Some(0), 0));
                }
            }
            Ok(counts)
        })
    }
}

impl StoredMail for Database {
    fn stored_folder_counts(&self, account: &str) -> Result<Vec<(String, Option<i64>, i64)>, Fault> {
        self.folder_counts(account, false)
    }

    fn synced_folder_counts(&self, account: &str) -> Result<Vec<(String, Option<i64>, i64)>, Fault> {
        self.folder_counts(account, true)
    }

    fn stored_folders(&self, account: &str) -> Result<Vec<String>, Fault> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT folder FROM messages WHERE account=?1 UNION SELECT folder FROM sync_state WHERE account=?1",
            )?
            .query_map([account], |r| r.get(0))?
            .collect()
        })
    }

    fn view_counts(&self, accounts: &[String]) -> Result<ViewCounts, Fault> {
        self.read(|c| {
            let among = |alias: &str| format!("{alias}.account IN ({})", placeholders(accounts.len()));
            Ok(ViewCounts {
                snoozed: count(
                    c,
                    &format!(
                        "SELECT COUNT(*) FROM (SELECT DISTINCT m.account, m.thread_id FROM {} \
                         WHERE {} AND m.pending_removal IS NULL)",
                        lists::SNOOZED_MAIL,
                        among("m")
                    ),
                    accounts,
                )?,
                muted: count(
                    c,
                    &format!("SELECT COUNT(*) FROM muted mu WHERE {} AND {}", among("mu"), has_mail("mu")),
                    accounts,
                )?,
                waiting: count(
                    c,
                    &format!(
                        "SELECT COUNT(*) FROM followups f WHERE {} AND f.kind!='replylater' AND {}",
                        among("f"),
                        awaited("f")
                    ),
                    accounts,
                )?,
                replylater: count(
                    c,
                    &format!(
                        "SELECT COUNT(*) FROM followups f WHERE {} AND f.kind='replylater' AND {}",
                        among("f"),
                        awaited("f")
                    ),
                    accounts,
                )?,
            })
        })
    }
}

fn count(c: &Connection, sql: &str, accounts: &[String]) -> rusqlite::Result<i64> {
    c.prepare_cached(sql)?.query_row(params_from_iter(accounts.iter()), |r| r.get(0))
}
