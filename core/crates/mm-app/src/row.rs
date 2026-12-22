//! A row of a list, the same in every shell and in every list: made from the columns the Mailbox reads of a copy and
//! its verdict, or from a search's result.

use mm_discovery::ports::Found;
use mm_kernel::addressees::FIRST as SENT_TO;
use mm_kernel::parsed::truthy;
use mm_kernel::{MessageKey, Refusal};
use mm_mailbox::listing::{self, SNIPPET_CHARS};
use mm_mailbox::ports::Row;
use mm_mailbox::roles::names_drafts;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One row as a list shows it, in every shell: the page's lists (`mm-server`'s views) and a session's own alike. What
/// every platform would have to agree on is decided here: which copy the row is, which name stands for the sender,
/// how much of the text shows, and what the AI's verdict asks of the person. A row of a list grouped by conversation
/// is its latest message, with what the rest of the conversation adds up to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MessageRow {
    pub key: MessageKey,
    /// The copy the row is: the account it is in, its folder there and its uid in that folder. With the key, they
    /// name it to the server.
    pub account: String,
    pub folder: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub uid: i64,
    /// The name its sender wrote, or their address where they wrote none.
    pub sender: String,
    /// The sender's address; empty where it has none.
    pub sender_address: String,
    /// The first few people its To and Cc name, each once, and how many more: a row of a person's own mail names them.
    pub sent_to: Vec<Addressee>,
    pub sent_to_more: u32,
    /// Empty where it has none.
    pub subject: String,
    pub snippet: String,
    /// Seconds since 1970 UTC; 0 when the message has no date. The shell formats it.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub date: i64,
    /// How long ago it came, as the list says it in the person's zone (`12m ago`, `yesterday`, `Oct 05`), or what a
    /// view that isn't a folder says in its place (`wakes tomorrow`, `Sent 3d ago · no reply`, `Reply later`). Empty in
    /// a session's own list, which knows no clock or zone: its shell formats `date`.
    pub when: String,
    /// In a conversation's row, whether any of it is unread, flagged or has a file.
    pub unread: bool,
    pub flagged: bool,
    pub attachment: bool,
    /// Whether it reads as junk.
    pub junk: bool,
    /// The conversation it is in; empty where it is in none.
    pub thread: String,
    /// How many of its conversation the row stands for in this list (1 unless the list is grouped by conversation),
    /// which is what filing the row takes, and how many the conversation holds in every folder, which is what opening
    /// it shows.
    pub count: u32,
    pub thread_count: u32,
    /// Whether the row stands for the whole conversation: opening it opens that, and a command names that with it
    /// (`RowName::conversation`). A row of drafts never does, as each draft is a letter of its own.
    pub whole: bool,
    /// What the AI's verdict asks of the person: whether it needs them, and whether it is worth a reply.
    pub needs_you: bool,
    pub reply_worthy: bool,
    /// The next step the AI wrote, and its summary: each empty where it wrote none.
    pub action: String,
    pub summary: String,
    /// The Inbox's bucket the classifier put it in, if it put it in one.
    pub bucket: Option<String>,
}

/// One person a message went to: the name it was written with, if any, and their address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Addressee {
    pub name: Option<String>,
    pub address: String,
}

impl MessageRow {
    /// The row a list shows of `row`, a copy as the Mailbox's lists read it (`mm_store::Store::rows`, or a folder's
    /// list's SQL), with a conversation's sums where the list is `grouped`, and `when` as the list says it. Refused
    /// where the copy has no key.
    pub fn listed(row: &Row, grouped: bool, when: String) -> Result<MessageRow, Refusal> {
        let key = listing::int(row, "message_key").ok_or_else(|| Refusal::storage("a listed message has no key"))?;
        let text = |name: &str| listing::text(row, name).unwrap_or_default();
        let yes = |name: &str| truthy(listing::col(row, name));
        let whole = |name: &str| listing::int(row, name).and_then(|n| u32::try_from(n).ok());
        let sender_address = text("from_addr").trim().to_owned();
        let sender =
            Some(text("from_name").trim()).filter(|name| !name.is_empty()).unwrap_or(&sender_address).to_owned();
        let people = mm_kernel::addressees::people(listing::text(row, "recipients"));
        let sent_to_more = u32::try_from(people.len().saturating_sub(SENT_TO)).unwrap_or(u32::MAX);
        let sent_to = people.into_iter().take(SENT_TO).map(|(name, address)| Addressee { name, address }).collect();
        let asks = listing::asks(row);
        let count = if grouped { whole("cnt").unwrap_or(1) } else { 1 };
        let drafts = || yes("all_drafts") || names_drafts(text("folder"));
        Ok(MessageRow {
            key: MessageKey(key),
            account: text("account").to_owned(),
            folder: text("folder").to_owned(),
            uid: listing::int(row, "uid").unwrap_or(0),
            sender,
            sender_address,
            sent_to,
            sent_to_more,
            subject: text("subject").to_owned(),
            snippet: snippet(text("snippet")),
            date: listing::int(row, "ts").unwrap_or(0),
            when,
            unread: if grouped { yes("unread") } else { !yes("seen") },
            flagged: yes(if grouped { "any_flagged" } else { "flagged" }),
            attachment: yes(if grouped { "any_attach" } else { "has_attach" }),
            junk: yes("is_junk"),
            thread: text("thread_id").to_owned(),
            count,
            thread_count: whole("thread_count").filter(|n| *n > 0).unwrap_or(count),
            whole: count > 1 && !text("thread_id").is_empty() && !drafts(),
            needs_you: asks.needs_you,
            reply_worthy: asks.reply_worthy,
            action: text("action").trim().to_owned(),
            summary: text("summary").chars().take(listing::SUMMARY_CHARS).collect(),
            bucket: Some(text("bucket")).filter(|bucket| !bucket.is_empty()).map(str::to_owned),
        })
    }

    /// The row a list shows of a search's result (`mm_discovery::search::Search::placed`): a copy of its own, read as
    /// `listed` reads one a folder lists, with `when` as the search says it (`Listed`). A result says nothing of its
    /// conversation's size or of the AI's summary, so its row says it stands for itself and shows none. Refused where
    /// the copy has no key.
    pub fn found(found: &Found, when: String) -> Result<MessageRow, Refusal> {
        let mut row = Row::new();
        let mut put = |name: &str, value: Value| _ = row.insert(name.to_owned(), value);
        put("message_key", json!(found.key));
        put("uid", json!(found.uid));
        put("account", json!(found.account));
        put("folder", json!(found.folder));
        put("from_addr", json!(found.from_addr));
        put("from_name", json!(found.from_name));
        put("recipients", json!(found.recipients));
        put("subject", json!(found.subject));
        put("snippet", json!(found.snippet));
        put("ts", json!(found.ts));
        put("seen", json!(found.seen));
        put("flagged", json!(found.flagged));
        put("has_attach", json!(found.has_attach));
        put("is_junk", json!(found.is_junk));
        put("bucket", json!(found.bucket));
        put("thread_id", json!(found.thread_id));
        put("importance", json!(found.importance));
        put("category", json!(found.category));
        put("action", json!(found.action));
        MessageRow::listed(&row, false, when)
    }
}

/// The text a list shows: whitespace folded to single spaces, cut at a character boundary at the length the Mailbox's
/// own list rows are cut to (`listing::SNIPPET_CHARS`), so a copy's snippet reads the same in every list.
fn snippet(text: &str) -> String {
    let mut out = String::with_capacity(SNIPPET_CHARS + 4);
    let mut chars = 0;
    for word in text.split_whitespace() {
        if chars > 0 {
            out.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars == SNIPPET_CHARS {
                return out;
            }
            out.push(c);
            chars += 1;
        }
        if chars >= SNIPPET_CHARS {
            return out;
        }
    }
    out
}

#[cfg(test)]
mod tests;
