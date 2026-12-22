//! The conditions that more than one context's queries ask, each said here alone: so a list, the count beside it and
//! the brief leave out the same mail. Each is SQL on a row by the name it goes by in the query.

/// The message `m` is snoozed.
pub(crate) fn snoozed(m: &str) -> String {
    format!("({m}.message_key, {m}.folder) IN (SELECT message_key, folder FROM snoozes)")
}

/// It isn't. One with no key isn't snoozed, where a NOT IN would leave it out of every list.
pub(crate) fn not_snoozed(m: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.message_key={m}.message_key AND z.folder={m}.folder)")
}

/// The conversation of `t`, a message or what is kept of a conversation, isn't muted.
pub(crate) fn not_muted(t: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM muted mu WHERE mu.account={t}.account AND mu.thread_id={t}.thread_id)")
}

/// Some mail of the conversation of `t` isn't on its way out.
pub(crate) fn has_mail(t: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM messages hm WHERE hm.account={t}.account AND hm.thread_id={t}.thread_id \
         AND hm.pending_removal IS NULL)"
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
