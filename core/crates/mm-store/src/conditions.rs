//! The conditions that more than one context's queries ask, each said here alone: so a list, the count beside it and
//! the brief leave out the same mail. Each is SQL on a row by the name it goes by in the query.
//!
//! Nothing gathers statistics of this database, so SQLite can't know that a person marks few conversations and has much
//! mail: a query says itself that mail is found by its conversation (`INDEXED BY idx_msg_thread`), never by its account.

use mm_kernel::verdict::ACTION_NEEDED;

/// The message `m` is snoozed.
pub(crate) fn snoozed(m: &str) -> String {
    format!("({m}.message_key, {m}.folder) IN (SELECT message_key, folder FROM snoozes)")
}

/// It isn't. One with no key isn't snoozed, where a NOT IN would leave it out of every list.
pub(crate) fn not_snoozed(m: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.message_key={m}.message_key AND z.folder={m}.folder)")
}

/// The conversation of `t`, a message or what is kept of a conversation, is muted.
pub(crate) fn muted(t: &str) -> String {
    format!("EXISTS (SELECT 1 FROM muted mu WHERE mu.account={t}.account AND mu.thread_id={t}.thread_id)")
}

pub(crate) fn not_muted(t: &str) -> String {
    format!("NOT {}", muted(t))
}

/// Some mail of the conversation of `t` isn't on its way out.
pub(crate) fn has_mail(t: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM messages hm INDEXED BY idx_msg_thread WHERE hm.account={t}.account \
         AND hm.thread_id={t}.thread_id AND hm.pending_removal IS NULL)"
    )
}

/// The AI's verdict `s` says its message is worth a reply, as `mm_kernel::verdict` says it.
pub(crate) fn reply_worthy(s: &str) -> String {
    format!("({s}.importance>=4 OR {s}.category='{ACTION_NEEDED}')")
}

/// It says the message needs you: worth a reply, or with a next step.
pub(crate) fn needs_you(s: &str) -> String {
    format!("({} OR TRIM(COALESCE({s}.action,''))!='')", reply_worthy(s))
}

/// The conversations marked in `table`, each as `t`, with their mail `m`.
pub(crate) fn marked_mail(table: &str, t: &str) -> String {
    format!(
        "{table} {t} JOIN messages m INDEXED BY idx_msg_thread ON m.account={t}.account AND m.thread_id={t}.thread_id"
    )
}

/// The follow-up `f` is one a person waits by: due, of a conversation that isn't muted and has mail to show.
pub(crate) fn awaited(f: &str) -> String {
    format!("{f}.state='due' AND {} AND {}", not_muted(f), has_mail(f))
}

/// The message `m` is the latest of its conversation, of those not on their way out: a draft only where it has nothing
/// else, so a reply being written never stands for the conversation.
pub(crate) fn latest_of_thread(m: &str) -> String {
    format!(
        "{m}.pk=(SELECT pk FROM messages m2 WHERE m2.account={m}.account AND m2.thread_id={m}.thread_id \
         AND m2.pending_removal IS NULL ORDER BY m2.draft, m2.ts DESC, m2.pk DESC LIMIT 1)"
    )
}

/// How many messages the conversation of `t` holds, as opening it shows them: in every folder of its account, each
/// Message-ID once, a copy with none alone, none on its way out.
pub(crate) fn thread_count(t: &str) -> String {
    format!(
        "(SELECT COUNT(DISTINCT COALESCE(NULLIF(TRIM(tm.message_id), ''), 'pk:' || tm.pk)) FROM messages tm \
         WHERE tm.account={t}.account AND tm.thread_id={t}.thread_id AND tm.pending_removal IS NULL)"
    )
}

/// A sync has read some of the folder of this `sync_state` row. One stands before that too: a move there leaves how its
/// mail is numbered, and a sync that fails what went wrong.
pub(crate) const READ_HERE: &str = "scan_state<>'never'";

#[cfg(test)]
mod tests {
    use mm_kernel::verdict::Asks;
    use rusqlite::Connection;

    use super::*;

    /// Few conversations are marked, and an account's mail is much: a plan that begins with the mail reads all of it.
    #[test]
    fn the_mail_of_what_is_marked_is_found_by_its_conversation() -> rusqlite::Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(include_str!("schema_v51.sql"))?;
        for (table, t, which) in [("followups", "f", awaited("f")), ("muted", "mu", has_mail("mu"))] {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT m.pk, {} FROM {} WHERE {t}.account IN (?, ?) AND {which} AND {}",
                thread_count("m"),
                marked_mail(table, t),
                latest_of_thread("m")
            );
            let plan = c.prepare(&sql)?.query_map(["a", "b"], |r| r.get(3))?.collect::<Result<Vec<String>, _>>()?;
            let of_mail = |step: &&String| matches!(step.split(' ').nth(1), Some("m" | "hm" | "m2" | "tm"));
            let reads: Vec<_> = plan.iter().filter(of_mail).collect();
            assert_eq!(reads.len(), 4, "{plan:?}");
            assert!(reads.iter().all(|step| step.contains("idx_msg_thread (thread_id=?)")), "{plan:?}");
        }
        Ok(())
    }

    #[test]
    fn a_verdict_asks_in_sql_what_it_asks_in_the_kernel() -> rusqlite::Result<()> {
        let c = Connection::open_in_memory()?;
        let asked = format!(
            "SELECT IFNULL({}, 0), IFNULL({}, 0) FROM (SELECT ?1 AS importance, ?2 AS category, ?3 AS action) s",
            needs_you("s"),
            reply_worthy("s")
        );
        for importance in [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)] {
            for category in [None, Some(""), Some("info"), Some(ACTION_NEEDED)] {
                for action in [None, Some(""), Some("  "), Some("Reply by Friday")] {
                    let asks = Asks::of(importance, category, action, false);
                    let sql = c.query_row(&asked, (importance, category, action), |r| Ok((r.get(0)?, r.get(1)?)))?;
                    assert_eq!(sql, (asks.needs_you, asks.reply_worthy), "{importance:?} {category:?} {action:?}");
                }
            }
        }
        Ok(())
    }
}
