//! What the digest reads: the Inbox's kept mail the AI found worth something, none on its way out, snoozed or muted,
//! as the Inbox lists it, and how much is stored all told. A copy filed elsewhere is no longer the brief's, and is
//! never listed twice.

use mm_kernel::errors::Fault;
use mm_mailbox::ports::{DigestReads, Row};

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

const COUNTS: [(&str, &str); 3] = [
    ("total", "SELECT COUNT(*) FROM messages"),
    ("kept", "SELECT COUNT(*) FROM messages WHERE is_junk=0"),
    ("summarized", "SELECT COUNT(*) FROM messages m JOIN assessments s ON s.message_key=m.message_key"),
];

impl DigestReads for Database {
    fn digest(&self, limit: i64) -> Result<Vec<Row>, Fault> {
        self.read(|c| rows_of(c, &digest_sql(), [limit]))
    }

    fn stored_counts(&self) -> Result<Vec<(&'static str, i64)>, Fault> {
        self.read(|c| COUNTS.iter().map(|(name, sql)| Ok((*name, c.query_row(sql, [], |r| r.get(0))?))).collect())
    }
}
