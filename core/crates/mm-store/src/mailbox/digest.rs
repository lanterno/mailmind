//! What the digest reads: the Inbox's kept mail the AI found worth something, none on its way out, snoozed or muted,
//! as the Inbox lists it, and what is stored all told. A copy filed elsewhere is no longer the brief's, and is never
//! counted twice.

use mm_kernel::errors::Fault;
use mm_mailbox::ports::{DigestReads, StoredDigest};

use super::lists::rows_of;
use crate::conditions::{not_muted, not_snoozed};
use crate::db::Database;

fn digest_sql() -> String {
    format!(
        "SELECT m.*, s.summary, s.importance, s.category, s.action \
         FROM messages m JOIN assessments s ON s.message_key=m.message_key \
         WHERE m.folder='INBOX' AND m.is_junk=0 AND m.pending_removal IS NULL AND s.importance>=1 AND {} AND {} \
         ORDER BY s.importance DESC, m.ts DESC LIMIT ?",
        not_snoozed("m"),
        not_muted("m")
    )
}

const STATS: [(&str, &str); 5] = [
    ("total", "SELECT COUNT(*) FROM messages"),
    ("kept", "SELECT COUNT(*) FROM messages WHERE is_junk=0"),
    ("summarized", "SELECT COUNT(*) FROM messages m JOIN assessments s ON s.message_key=m.message_key"),
    ("verified", "SELECT COUNT(*) FROM messages WHERE verified=1"),
    (
        "needs",
        "SELECT COUNT(*) FROM messages m LEFT JOIN assessments s ON s.message_key=m.message_key \
         WHERE m.is_junk=0 AND s.message_key IS NULL",
    ),
];

impl DigestReads for Database {
    fn digest(&self, limit: i64) -> Result<StoredDigest, Fault> {
        self.read(|c| {
            let rows = rows_of(c, &digest_sql(), [limit])?;
            let mut stats = [("", 0); 5];
            for (slot, (name, sql)) in stats.iter_mut().zip(STATS) {
                *slot = (name, c.prepare_cached(sql)?.query_row([], |r| r.get(0))?);
            }
            Ok(StoredDigest { rows, stats })
        })
    }
}
