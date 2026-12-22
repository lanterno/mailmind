//! Attention's tables: `snoozes`, `muted`, `followups` and `tasks`, and the undo stack its use cases push on. Each
//! call is one block. A mute marking its thread read, and a snooze waking read mail unread, queue that flag change for
//! the server in their own block. A snooze and a mute each put their undo entry on the stack in their own block too.
//!
//! The minute's round of follow-ups runs as SQL over every thread at once. Each statement is built condition by
//! condition.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use mm_attention::followups::FollowUp;
use mm_attention::ports::{
    AttentionBook, Copy, FollowUpChange, Message, MuteFound, MuteUndo, Named, SnoozeUndo, TaskRow, WaitingRow,
};
use mm_attention::snoozing::Restoration;
use mm_kernel::errors::Fault;
use mm_kernel::seams::Clock;
use mm_kernel::{MailConversation, MessageCopy, RowName};
use rusqlite::{Connection, OptionalExtension, Row, named_params, params};
use serde_json::Value;

use crate::blocks;
use crate::copies::{copy_pk, message_pk};
use crate::db::Database;
use crate::discovery::not_snoozed_sql;
use crate::mailbox::lists::latest_of_thread;
use crate::mailbox_sync::{index_message, queue_or_show};

/// Attention's view of the database.
pub struct AttentionStore {
    db: Arc<Database>,
}

impl fmt::Debug for AttentionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AttentionStore(..)")
    }
}

impl AttentionStore {
    pub fn new(db: Arc<Database>) -> AttentionStore {
        AttentionStore { db }
    }
}

fn message(c: &Connection, pk: i64) -> rusqlite::Result<Option<Message>> {
    c.prepare_cached(
        "SELECT m.pk, m.account, m.thread_id, m.message_key, m.folder, m.seen, z.until AS snooze_until FROM messages m \
         LEFT JOIN snoozes z ON z.message_key=m.message_key AND z.folder=m.folder WHERE m.pk=?",
    )?
    .query_row([pk], message_of)
    .optional()
}

fn message_of(r: &Row) -> rusqlite::Result<Message> {
    Ok(Message {
        pk: r.get("pk")?,
        account: r.get("account")?,
        thread_id: r.get("thread_id")?,
        key: r.get("message_key")?,
        folder: r.get("folder")?,
        seen: r.get::<_, Option<i64>>("seen")?.unwrap_or(0) != 0,
        snooze_until: r.get("snooze_until")?,
    })
}

/// The conversation `row` is in: its message's now, wherever that is, or where the message has gone the one the row
/// names, while any of that is here. Never a pk standing in for a thread id: a mute kept so would match no thread and
/// outlive none.
fn conversation_of(
    c: &Connection,
    RowName { copy, conversation }: &RowName,
) -> rusqlite::Result<Option<MailConversation>> {
    if let Some(pk) = message_pk(c, copy.key.0, Some(&copy.folder), Some(copy.uid))? {
        let now = message(c, pk)?;
        return Ok(now.and_then(|m| {
            let thread_id = m.thread_id.filter(|id| !id.is_empty())?;
            Some(MailConversation { account: m.account, thread_id })
        }));
    }
    let Some(named) = conversation.as_ref().filter(|it| !it.thread_id.is_empty()) else { return Ok(None) };
    let here = c
        .prepare_cached("SELECT 1 FROM messages INDEXED BY idx_msg_thread WHERE account=? AND thread_id=?")?
        .exists([&named.account, &named.thread_id])?;
    Ok(here.then(|| named.clone()))
}

/// The pks `row` names: its copy's, or where it stands for a conversation all of that, in every folder. None where
/// nothing of it is there any more, or all of it is on its way out.
fn pks_of(c: &Connection, row: &RowName) -> rusqlite::Result<Vec<i64>> {
    if row.conversation.is_some()
        && let Some(it) = conversation_of(c, row)?
    {
        return c
            .prepare_cached("SELECT pk FROM messages WHERE account=? AND thread_id=? AND pending_removal IS NULL")?
            .query_map([it.account, it.thread_id], |r| r.get(0))?
            .collect();
    }
    let MessageCopy { key, folder, uid } = &row.copy;
    let Some(pk) = copy_pk(c, key.0, folder, Some(*uid))? else { return Ok(Vec::new()) };
    let here = c.prepare_cached("SELECT 1 FROM messages WHERE pk=? AND pending_removal IS NULL")?.exists([pk])?;
    Ok(here.then_some(pk).into_iter().collect())
}

/// The messages `rows` name, each once, all read before any of them changes: two copies in one folder share a snooze.
fn named(c: &Connection, rows: &[RowName]) -> rusqlite::Result<Named> {
    let mut seen = BTreeSet::new();
    let mut named = Named::default();
    for row in rows {
        let pks = pks_of(c, row)?;
        named.rows_failed += usize::from(pks.is_empty());
        for pk in pks {
            if seen.insert(pk) {
                named.messages.extend(message(c, pk)?);
            }
        }
    }
    Ok(named)
}

/// Hide message `pk` until `until`. It's kept under the message's key and folder, so it outlives the row: a copy that
/// arrives in that folder is hidden too.
fn set_snooze(c: &Connection, pk: i64, until: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT OR REPLACE INTO snoozes(message_key, folder, until) \
         SELECT message_key, folder, ? FROM messages WHERE pk=? AND message_key IS NOT NULL",
    )?
    .execute(params![until, pk])?;
    Ok(())
}

fn clear_snooze(c: &Connection, pk: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "DELETE FROM snoozes WHERE (message_key, folder) IN (SELECT message_key, folder FROM messages WHERE pk=?)",
    )?
    .execute([pk])?;
    Ok(())
}

fn copy_of(r: &Row) -> rusqlite::Result<Copy> {
    Ok(Copy { key: r.get("message_key")?, folder: r.get("folder")? })
}

/// The pk the message with this key has now in `folder`, the newest where there are two, or None.
fn copy_in_folder(c: &Connection, copy: &Copy) -> rusqlite::Result<Option<i64>> {
    c.prepare_cached("SELECT pk FROM messages WHERE message_key=? AND folder=? ORDER BY pk DESC LIMIT 1")?
        .query_row(params![copy.key, copy.folder], |r| r.get(0))
        .optional()
}

fn follow_up(c: &Connection, account: &str, thread_id: &str) -> rusqlite::Result<Option<FollowUp>> {
    c.prepare_cached(
        "SELECT kind, state, first_sent_ts, last_msg_ts, due_ts, created_at, resolved_at FROM followups \
         WHERE account=? AND thread_id=?",
    )?
    .query_row([account, thread_id], |r| {
        Ok(FollowUp {
            kind: r.get("kind")?,
            state: r.get("state")?,
            first_sent_ts: r.get("first_sent_ts")?,
            last_msg_ts: r.get("last_msg_ts")?,
            due_ts: r.get("due_ts")?,
            created_at: r.get("created_at")?,
            resolved_at: r.get("resolved_at")?,
        })
    })
    .optional()
}

/// The follow-up of `account`'s thread as `change` makes it, given it as it stands and when the thread's latest came.
fn change_follow_up(
    c: &Connection,
    account: &str,
    thread_id: &str,
    change: &mut dyn FnMut(Option<FollowUp>, Option<i64>) -> FollowUpChange,
) -> rusqlite::Result<()> {
    let last_ts: Option<i64> = c
        .prepare_cached("SELECT MAX(ts) FROM messages WHERE account=? AND thread_id=? AND draft=0")?
        .query_row([account, thread_id], |r| r.get(0))?;
    match change(follow_up(c, account, thread_id)?, last_ts) {
        FollowUpChange::Nothing => {}
        FollowUpChange::Put(f) => {
            c.prepare_cached(
                "INSERT OR REPLACE INTO followups(account,thread_id,kind,state,first_sent_ts,last_msg_ts,\
                 due_ts,created_at,resolved_at) VALUES(?,?,?,?,?,?,?,?,?)",
            )?
            .execute(params![
                account,
                thread_id,
                f.kind,
                f.state,
                f.first_sent_ts,
                f.last_msg_ts,
                f.due_ts,
                f.created_at,
                f.resolved_at
            ])?;
        }
        FollowUpChange::Settle(f) => {
            c.prepare_cached("UPDATE followups SET state=?, resolved_at=? WHERE account=? AND thread_id=?")?
                .execute(params![f.state, f.resolved_at, account, thread_id])?;
        }
        FollowUpChange::Delete => {
            c.prepare_cached("DELETE FROM followups WHERE account=? AND thread_id=?")?.execute([account, thread_id])?;
        }
    }
    Ok(())
}

/// Mute `conversation` unless it is muted already (None), its unread members marked read, here and on their server.
fn mute(c: &Connection, conversation: &MailConversation, when: &str) -> rusqlite::Result<Option<MuteFound>> {
    let named = [conversation.account.as_str(), conversation.thread_id.as_str()];
    if c.prepare_cached("SELECT 1 FROM muted WHERE account=? AND thread_id=?")?.exists(named)? {
        return Ok(None);
    }
    let unread: Vec<(i64, Copy)> = c
        .prepare_cached("SELECT pk, message_key, folder FROM messages WHERE account=? AND thread_id=? AND seen=0")?
        .query_map(named, |r| Ok((r.get("pk")?, copy_of(r)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (pk, _) in &unread {
        blocks::queue_flags(c, *pk, &[("seen", true)], &format!("mute:{pk}:{when}"), when)?;
    }
    let member = c
        .prepare_cached(
            "SELECT message_key, folder FROM messages WHERE account=? AND thread_id=? \
             AND message_key IS NOT NULL LIMIT 1",
        )?
        .query_row(named, copy_of)
        .optional()?;
    c.prepare_cached("INSERT OR IGNORE INTO muted(account, thread_id, muted_at) VALUES(?,?,?)")?.execute(params![
        conversation.account,
        conversation.thread_id,
        when
    ])?;
    let unread = unread.into_iter().map(|(_, copy)| copy).collect();
    Ok(Some(MuteFound { conversation: conversation.clone(), unread, member }))
}

fn unmute(c: &Connection, account: &str, thread_id: &str) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM muted WHERE account=? AND thread_id=?")?.execute([account, thread_id])?;
    Ok(())
}

const MUTED: &str =
    "EXISTS (SELECT 1 FROM muted mu WHERE mu.account=followups.account AND mu.thread_id=followups.thread_id)";

/// A `sent` follow-up comes due: `COMES_DUE`'s sent_and_pending, past_the_grace, no_answer_since and not_muted.
fn promote_sql() -> String {
    let comes_due = [
        "kind='sent' AND state='pending'".to_owned(),
        "first_sent_ts <= :cutoff".to_owned(),
        "NOT EXISTS (SELECT 1 FROM messages m WHERE m.account=followups.account \
         AND m.thread_id=followups.thread_id AND m.ts > followups.first_sent_ts \
         AND lower(m.from_addr) <> lower(followups.account))"
            .to_owned(),
        format!("NOT {MUTED}"),
    ];
    format!("UPDATE followups SET state='due', due_ts=:now WHERE {}", comes_due.join(" AND "))
}

/// A `received` nudge: `RECEIVED_NUDGE`'s conditions, in its order.
fn detect_sql() -> String {
    let reply_worthy = format!("(s.importance>=4 OR s.category='{}')", mm_kernel::verdict::ACTION_NEEDED);
    let nudge = [
        "m.thread_id IS NOT NULL AND m.thread_id != ''".to_owned(),
        "m.seen=1".to_owned(),
        "m.answered=0".to_owned(),
        "m.is_junk=0".to_owned(),
        "m.ts <= :cutoff".to_owned(),
        "m.ts >= :floor".to_owned(),
        "m.pk=(SELECT pk FROM messages m2 WHERE m2.account=m.account AND m2.thread_id=m.thread_id \
         AND m2.draft=0 ORDER BY m2.ts DESC, m2.pk DESC LIMIT 1)"
            .to_owned(),
        not_snoozed_sql("m"),
        format!(
            "EXISTS (SELECT 1 FROM messages mi JOIN assessments s ON s.message_key=mi.message_key \
             WHERE mi.account=m.account AND mi.thread_id=m.thread_id AND {reply_worthy})"
        ),
        "lower(m.from_addr) <> lower(m.account)".to_owned(),
        // A message of mine answers only what came before it: the one that began the conversation answers nothing.
        "NOT EXISTS (SELECT 1 FROM messages mo WHERE mo.account=m.account AND mo.draft=0 \
         AND mo.thread_id=m.thread_id AND lower(mo.from_addr)=lower(m.account) \
         AND EXISTS (SELECT 1 FROM messages th WHERE th.account=mo.account AND th.thread_id=mo.thread_id \
         AND th.draft=0 AND lower(th.from_addr) <> lower(th.account) AND th.ts < mo.ts))"
            .to_owned(),
        "NOT EXISTS (SELECT 1 FROM muted mu WHERE mu.account=m.account AND mu.thread_id=m.thread_id)".to_owned(),
        "NOT EXISTS (SELECT 1 FROM followups f WHERE f.account=m.account AND f.thread_id=m.thread_id)".to_owned(),
    ];
    format!(
        "INSERT OR IGNORE INTO followups(account,thread_id,kind,state,last_msg_ts,due_ts,created_at) \
         SELECT m.account, m.thread_id, 'received', 'due', m.ts, :now, :when FROM messages m WHERE {}",
        nudge.join(" AND ")
    )
}

/// What meets a live follow-up's commitment: `MET`'s muted, they_answered and i_replied. A reply is one only where it
/// came after what the follow-up is about (`last_msg_ts`): a message of mine before it, as the one that began the
/// conversation, answers nothing. The minute's round and the end of a sync both ask it.
pub(crate) fn resolve_sql() -> String {
    let met = [
        MUTED.to_owned(),
        "(followups.kind='sent' AND EXISTS (SELECT 1 FROM messages m WHERE m.account=followups.account \
         AND m.thread_id=followups.thread_id AND m.ts > IFNULL(followups.first_sent_ts,0) \
         AND lower(m.from_addr) <> lower(followups.account)))"
            .to_owned(),
        "(followups.kind IN ('received','replylater') AND EXISTS (SELECT 1 FROM messages m \
         WHERE m.account=followups.account AND m.thread_id=followups.thread_id AND \
         ((m.answered=1 AND m.ts >= IFNULL(followups.last_msg_ts,0)) OR \
         (lower(m.from_addr)=lower(followups.account) AND m.draft=0 AND m.ts > IFNULL(followups.last_msg_ts,0)))))"
            .to_owned(),
    ];
    format!("DELETE FROM followups WHERE account=? AND state IN ('pending','due') AND ({})", met.join(" OR "))
}

/// A received nudge that has nagged long enough: `EXPIRES`'s received, live and past_its_lifetime.
const EXPIRE: &str = "DELETE FROM followups WHERE kind='received' AND state IN ('pending','due') AND \
                      last_msg_ts IS NOT NULL AND last_msg_ts < :floor";

fn due_keys(c: &Connection) -> rusqlite::Result<BTreeSet<(String, String)>> {
    c.prepare_cached("SELECT account, thread_id FROM followups WHERE state='due'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// The messages of the conversation row `m` is in, as opening it shows them.
const THREAD_COUNT: &str = "(SELECT COUNT(DISTINCT COALESCE(NULLIF(TRIM(tm.message_id), ''), 'pk:' || tm.pk)) \
                            FROM messages tm WHERE tm.account=m.account AND tm.thread_id=m.thread_id \
                            AND tm.pending_removal IS NULL)";

fn task_rows(c: &Connection, id: Option<i64>) -> rusqlite::Result<Vec<TaskRow>> {
    let only = if id.is_some() { "WHERE t.id=? " } else { "" };
    let sql = format!(
        "SELECT t.id, t.account, t.message_key, t.title, t.due, t.done_at, m.folder, m.uid, m.thread_id, \
         m.subject, m.from_name, m.from_addr \
         FROM tasks t LEFT JOIN messages m ON m.pk=COALESCE( \
             (SELECT pk FROM messages WHERE message_key=t.message_key AND folder=t.folder \
              AND pending_removal IS NULL ORDER BY pk DESC LIMIT 1), \
             (SELECT pk FROM messages WHERE message_key=t.message_key AND pending_removal IS NULL \
              ORDER BY pk DESC LIMIT 1)) \
         {only}ORDER BY t.done_at IS NOT NULL, t.due IS NULL, t.due, t.id"
    );
    let mut statement = c.prepare_cached(&sql)?;
    let row = |r: &Row| {
        Ok(TaskRow {
            id: r.get("id")?,
            account: r.get("account")?,
            key: r.get("message_key")?,
            title: r.get("title")?,
            due: r.get("due")?,
            done_at: r.get("done_at")?,
            folder: r.get("folder")?,
            uid: r.get("uid")?,
            thread_id: r.get("thread_id")?,
            subject: r.get("subject")?,
            from_name: r.get("from_name")?,
            from_addr: r.get("from_addr")?,
        })
    };
    match id {
        Some(id) => statement.query_map([id], row)?.collect(),
        None => statement.query_map([], row)?.collect(),
    }
}

fn flag(r: &Row, name: &str) -> rusqlite::Result<bool> {
    Ok(r.get::<_, Option<i64>>(name)?.unwrap_or(0) != 0)
}

impl AttentionBook for AttentionStore {
    fn conversations(&self, rows: &[RowName]) -> Result<Vec<Option<MailConversation>>, Fault> {
        self.db.read(|c| rows.iter().map(|row| conversation_of(c, row)).collect())
    }

    fn snooze(&self, rows: &[RowName], until: i64, undo: &SnoozeUndo<'_>) -> Result<Named, Fault> {
        self.db.write(|c| {
            let snoozed = named(c, rows)?;
            snoozed.messages.iter().try_for_each(|message| set_snooze(c, message.pk, until))?;
            // In this block: the snooze and the entry that takes it back land together, or neither does.
            if !snoozed.messages.is_empty() {
                blocks::push_undo(c, &[(undo.entry)(&snoozed.messages)], undo.group, undo.now)?;
            }
            Ok(snoozed)
        })
    }

    fn unsnooze(&self, rows: &[RowName]) -> Result<Named, Fault> {
        self.db.write(|c| {
            let woken = named(c, rows)?;
            woken.messages.iter().try_for_each(|message| clear_snooze(c, message.pk))?;
            Ok(woken)
        })
    }

    fn wake_due(&self, now: i64, when: &str, queue: bool) -> Result<(Vec<Message>, bool), Fault> {
        self.db.write(|c| {
            // A snooze come due with no copy left in its folder ends here: the message was filed, and bringing it
            // back later isn't waking it.
            c.prepare_cached(
                "DELETE FROM snoozes WHERE until<=? AND NOT EXISTS \
                 (SELECT 1 FROM messages m WHERE m.message_key=snoozes.message_key AND m.folder=snoozes.folder)",
            )?
            .execute([now])?;
            let due: Vec<Message> = c
                .prepare_cached(
                    "SELECT m.pk, m.account, m.thread_id, m.message_key, m.folder, m.seen, z.until AS snooze_until \
                     FROM snoozes z CROSS JOIN messages m ON m.message_key=z.message_key AND m.folder=z.folder \
                     WHERE z.until<=?",
                )?
                .query_map([now], message_of)?
                .collect::<rusqlite::Result<_>>()?;
            let mut marked = false;
            for r in &due {
                clear_snooze(c, r.pk)?;
                // What wakes comes back unread; one already unread asks nothing of its server.
                if r.seen {
                    marked |= queue_or_show(c, r.pk, &[("seen", false)], &format!("wake:{}:{now}", r.pk), when, queue)?;
                }
            }
            Ok((due, marked))
        })
    }

    fn restore_snoozes(&self, restored: &[Restoration]) -> Result<(), Fault> {
        self.db.write(|c| {
            for r in restored {
                let pk = match &r.place {
                    Some(place) => copy_in_folder(c, place)?,
                    None => Some(r.pk),
                };
                let Some(pk) = pk else { continue };
                match r.until {
                    Some(until) => set_snooze(c, pk, until)?,
                    None => clear_snooze(c, pk)?,
                }
                index_message(c, pk)?;
            }
            Ok(())
        })
    }

    fn mute(
        &self,
        conversations: &[MailConversation],
        when: &str,
        undo: &MuteUndo<'_>,
    ) -> Result<Vec<MuteFound>, Fault> {
        self.db.write(|c| {
            let mut muted = Vec::new();
            for conversation in conversations {
                muted.extend(mute(c, conversation, when)?);
            }
            // In this block: the mute and the entries that take it back land together, or neither does.
            let entries: Vec<Value> = muted.iter().map(undo.entry).collect();
            blocks::push_undo(c, &entries, undo.group, undo.now)?;
            Ok(muted)
        })
    }

    fn unmute(&self, conversations: &[MailConversation]) -> Result<(), Fault> {
        self.db.write(|c| conversations.iter().try_for_each(|it| unmute(c, &it.account, &it.thread_id)))
    }

    fn unmute_reversed(
        &self,
        account: &str,
        thread_id: &str,
        member: Option<&Copy>,
        marked: &[Copy],
        when: &str,
    ) -> Result<bool, Fault> {
        self.db.write(|c| {
            // A merge moves a mute to the thread that took this one in, and the entry doesn't hear of it: ask the
            // member which thread it is in now. One filed elsewhere since can't say.
            let mut threads = BTreeSet::from([thread_id.to_owned()]);
            if let Some(pk) = member.map(|m| copy_in_folder(c, m)).transpose()?.flatten()
                && let Some(now) = message(c, pk)?.and_then(|m| m.thread_id).filter(|t| !t.is_empty())
            {
                threads.insert(now);
            }
            for thread in &threads {
                unmute(c, account, thread)?;
            }
            let mut queued = false;
            for copy in marked {
                if let Some(pk) = copy_in_folder(c, copy)? {
                    queued |= blocks::queue_flags(c, pk, &[("seen", false)], &format!("unmute:{pk}:{when}"), when)?;
                }
            }
            Ok(queued)
        })
    }

    fn follow_ups(
        &self,
        conversations: &[MailConversation],
        change: &mut dyn FnMut(Option<FollowUp>, Option<i64>) -> FollowUpChange,
    ) -> Result<(), Fault> {
        self.db.write(|c| {
            conversations.iter().try_for_each(|it| change_follow_up(c, &it.account, &it.thread_id, &mut *change))
        })
    }

    fn follow_up_round(&self, accounts: &[String], now: i64, when: &str) -> Result<bool, Fault> {
        use mm_attention::followups::{EXPIRE_DAYS, GRACE_DAYS, days_before};
        self.db.write(|c| {
            let before = due_keys(c)?;
            // Resolve first, so what an answer met clears before anything is detected again.
            let resolve = resolve_sql();
            for account in accounts {
                c.prepare_cached(&resolve)?.execute([account])?;
            }
            c.prepare_cached(EXPIRE)?.execute(named_params! {":floor": days_before(now, EXPIRE_DAYS)})?;
            c.prepare_cached(&promote_sql())?
                .execute(named_params! {":now": now, ":cutoff": days_before(now, GRACE_DAYS)})?;
            c.prepare_cached(&detect_sql())?.execute(named_params! {
                ":now": now,
                ":when": when,
                ":cutoff": days_before(now, GRACE_DAYS),
                ":floor": days_before(now, EXPIRE_DAYS),
            })?;
            Ok(due_keys(c)? != before)
        })
    }

    fn resolve_follow_ups(&self, account: &str, answered: Option<&str>) -> Result<bool, Fault> {
        self.db.write(|c| {
            let before = due_keys(c)?;
            if let Some(thread_id) = answered {
                c.prepare_cached(
                    "DELETE FROM followups WHERE account=? AND thread_id=? AND kind IN ('received','replylater') \
                     AND state IN ('pending','due')",
                )?
                .execute([account, thread_id])?;
            }
            c.prepare_cached(&resolve_sql())?.execute([account])?;
            Ok(due_keys(c)? != before)
        })
    }

    fn waiting_on_others(&self, accounts: &[String], limit: i64) -> Result<Vec<WaitingRow>, Fault> {
        let marks = vec!["?"; accounts.len()].join(",");
        let sql = format!(
            "SELECT m.*, f.kind AS f_kind, f.first_sent_ts AS f_first_sent, f.due_ts AS f_due, \
             {THREAD_COUNT} AS thread_count \
             FROM followups f JOIN messages m ON m.account=f.account AND m.thread_id=f.thread_id \
             WHERE f.account IN ({marks}) AND f.state='due' AND f.kind='sent' \
             AND {} ORDER BY m.ts, m.pk LIMIT ?",
            latest_of_thread()
        );
        let mut given: Vec<&dyn rusqlite::ToSql> = accounts.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
        given.push(&limit);
        self.db.read(|c| {
            c.prepare(&sql)?
                .query_map(given.as_slice(), |r| {
                    Ok(WaitingRow {
                        key: r.get("message_key")?,
                        folder: r.get("folder")?,
                        uid: r.get("uid")?,
                        from_name: r.get("from_name")?,
                        from_addr: r.get("from_addr")?,
                        subject: r.get("subject")?,
                        date_iso: r.get("date_iso")?,
                        snippet: r.get("snippet")?,
                        seen: flag(r, "seen")?,
                        flagged: flag(r, "flagged")?,
                        has_attach: flag(r, "has_attach")?,
                        is_junk: flag(r, "is_junk")?,
                        bucket: r.get("bucket")?,
                        thread_id: r.get("thread_id")?,
                        ts: r.get("ts")?,
                        thread_count: r.get("thread_count")?,
                        account: r.get("account")?,
                        kind: r.get("f_kind")?,
                        first_sent: r.get("f_first_sent")?,
                        recipients: r.get("recipients")?,
                    })
                })?
                .collect()
        })
    }

    fn add_task(&self, pk: i64, title: &str, due: Option<&str>, when: &str) -> Result<Option<TaskRow>, Fault> {
        self.db.write(|c| {
            let Some(row) = message(c, pk)? else { return Ok(None) };
            let Some(key) = row.key else { return Ok(None) };
            // The same one confirmed again is the same row, with the date it was last given.
            c.prepare_cached(
                "INSERT INTO tasks(account, message_key, folder, title, due, created_at) VALUES(?,?,?,?,?,?) \
                 ON CONFLICT(message_key, title) DO UPDATE SET due=excluded.due",
            )?
            .execute(params![row.account, key, row.folder, title, due, when])?;
            let id: i64 = c
                .prepare_cached("SELECT id FROM tasks WHERE message_key=? AND title=?")?
                .query_row(params![key, title], |r| r.get(0))?;
            Ok(task_rows(c, Some(id))?.into_iter().next())
        })
    }

    fn tasks(&self) -> Result<Vec<TaskRow>, Fault> {
        self.db.read(|c| task_rows(c, None))
    }

    fn set_task_done(&self, id: i64, done_at: Option<&str>) -> Result<bool, Fault> {
        self.db.write(|c| {
            Ok(c.prepare_cached("UPDATE tasks SET done_at=? WHERE id=?")?.execute(params![done_at, id])? > 0)
        })
    }

    fn remove_task(&self, id: i64) -> Result<bool, Fault> {
        self.db.write(|c| Ok(c.prepare_cached("DELETE FROM tasks WHERE id=?")?.execute([id])? > 0))
    }
}

/// The undo stack, as Tidy's strip reads it (`undo`).
pub struct UndoStack {
    pub(crate) db: Arc<Database>,
    pub(crate) clock: Arc<dyn Clock>,
}

impl fmt::Debug for UndoStack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UndoStack(..)")
    }
}

impl UndoStack {
    pub fn new(db: Arc<Database>, clock: Arc<dyn Clock>) -> UndoStack {
        UndoStack { db, clock }
    }
}
