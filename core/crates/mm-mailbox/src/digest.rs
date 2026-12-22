//! What `/api/digest` answers: the items the brief is built from, and with them what the page needs of the rest of the
//! app as it opens: the accounts, the identities to send from, the sync's state and the AI's.
//!
//! The accounts are the ones configured, in the config's order, whether or not any of their mail is stored: an
//! account whose Inbox is filed empty, or whose first sync hasn't ended, still has its place on the rail.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

use mm_kernel::MessageCopy;
use mm_kernel::errors::Failure;
use mm_kernel::relative::rel_time;
use mm_kernel::seams::Clock;
use mm_kernel::when::iso;
use mm_kernel::zone::Zone;
use serde_json::{Map, Value, json};

use crate::listing::{asks, col, int, or, text, truthy};
use crate::lists::HeldRow;
use crate::ports::{AccountBook, AiStatus, DigestReads, Row, SyncStatus};

/// How many items the digest holds at most.
const LIMIT: i64 = 400;

#[derive(Debug)]
pub struct Digest {
    accounts: Arc<dyn AccountBook>,
    stored: Arc<dyn DigestReads>,
    syncing: Arc<dyn SyncStatus>,
    ai: Arc<dyn AiStatus>,
    /// How this process runs: `full` or `read-only`.
    profile: &'static str,
    clock: Arc<dyn Clock>,
    /// The person's, whose days an item's "yesterday" counts.
    zone: Arc<dyn Zone>,
}

impl Digest {
    pub fn new(
        accounts: Arc<dyn AccountBook>,
        stored: Arc<dyn DigestReads>,
        syncing: Arc<dyn SyncStatus>,
        ai: Arc<dyn AiStatus>,
        profile: &'static str,
        clock: Arc<dyn Clock>,
        zone: Arc<dyn Zone>,
    ) -> Digest {
        Digest { accounts, stored, syncing, ai, profile, clock, zone }
    }

    pub fn answer(&self) -> Result<Value, Failure> {
        let stored = self.stored.digest(LIMIT)?;
        let faces = self.accounts.faces()?;
        let now = self.clock.now();
        let named = |list: &[(String, Option<String>)], account: &Value| -> Value {
            let account = account.as_str().unwrap_or_default();
            list.iter().find(|(e, _)| e == account).and_then(|(_, v)| v.clone()).map_or(Value::Null, Value::String)
        };
        let items: Vec<Value> = stored
            .rows
            .iter()
            .map(|r| {
                let mut it = Map::new();
                for name in ["message_key", "uid", "account", "kind"] {
                    let key = if name == "message_key" { "key" } else { name };
                    it.insert(key.into(), col(r, name).clone());
                }
                it.insert("alias".into(), named(&faces.aliases, col(r, "account")));
                it.insert("from_name".into(), or(col(r, "from_name"), col(r, "from_addr").clone()));
                it.insert("from_addr".into(), col(r, "from_addr").clone());
                for (name, value) in mm_kernel::addressees::listed(text(r, "recipients")) {
                    it.insert(name.into(), value);
                }
                it.insert("subject".into(), or(col(r, "subject"), json!("(no subject)")));
                it.insert("when".into(), Value::String(rel_time(text(r, "date_iso"), now, &*self.zone)));
                it.insert("summary".into(), col(r, "summary").clone());
                it.insert("importance".into(), col(r, "importance").clone());
                let asks = asks(r);
                for (name, asked) in [
                    ("needs_you", asks.needs_you),
                    ("reply_worthy", asks.reply_worthy),
                    ("commitment_worthy", asks.commitment_worthy),
                    ("safe_to_file", asks.safe_to_file),
                ] {
                    it.insert(name.into(), Value::Bool(asked));
                }
                it.insert("category".into(), col(r, "category").clone());
                it.insert("action".into(), or(col(r, "action"), json!("")));
                let webmail = named(&faces.webmail, col(r, "account"));
                it.insert("link".into(), Value::String(deep_link(r, webmail.as_str())));
                it.insert("bucket".into(), col(r, "bucket").clone());
                for name in ["seen", "flagged", "has_attach"] {
                    it.insert(name.into(), Value::Bool(truthy(col(r, name))));
                }
                for name in ["thread_id", "folder", "ts"] {
                    it.insert(name.into(), col(r, name).clone());
                }
                Value::Object(it)
            })
            .collect();
        let stats: Map<String, Value> = stored.stats.iter().map(|(name, n)| ((*name).to_owned(), json!(n))).collect();
        let aliases: Map<String, Value> =
            faces.aliases.iter().map(|(e, a)| (e.clone(), a.clone().map_or(Value::Null, Value::String))).collect();
        let signatures: Map<String, Value> =
            faces.signatures.iter().map(|(e, s)| (e.clone(), Value::String(s.clone()))).collect();
        let colours: Map<String, Value> = faces.colours.iter().map(|(e, place)| (e.clone(), json!(place))).collect();
        let accounts = self.accounts.emails()?;
        Ok(json!({
            "items": items, "stats": stats, "accounts": accounts, "send_accounts": accounts,
            "aliases": aliases, "colours": colours, "signatures": signatures,
            "signature_default": faces.signature_default,
            "status": self.syncing.status(), "sync": self.syncing.sync(), "ai": self.ai.report()?,
            "profile": self.profile, "generated": iso(now),
        }))
    }

    /// One of the brief's lists, whole, each row the copy the digest holds and how long ago it came, as its items say
    /// it: what a shell holds as a view of it (#90). What needs you lists a conversation once, by its weightiest
    /// message, the weightiest first and then the newest, as the Inbox counts it; what is safe to file lists the copies
    /// so marked; and a topic, the copies the brief named for it, in its order, leaving out any the digest no longer
    /// holds. Each is marked as the digest's items mark it (`listing::asks`), which the page's brief lists by.
    pub fn list(&self, brief: &Brief) -> Result<Vec<HeldRow>, Failure> {
        let rows = self.stored.digest(LIMIT)?.rows;
        let now = self.clock.now();
        let number = |r: &Row, name: &str| int(r, name).unwrap_or(0);
        let chosen: Vec<Row> = match brief {
            Brief::NeedsYou => {
                let mut needs: Vec<Row> = rows.into_iter().filter(|r| asks(r).needs_you).collect();
                needs.sort_by_key(|r| Reverse((number(r, "importance"), number(r, "message_key"))));
                let mut listed = HashSet::new();
                needs.retain(|r| {
                    let account = text(r, "account").unwrap_or_default().to_owned();
                    let conversation = match text(r, "thread_id") {
                        Some(thread) => format!("thread {thread}"),
                        None => format!("message {}", number(r, "message_key")),
                    };
                    listed.insert((account, conversation))
                });
                needs
            }
            Brief::SafeToFile => rows.into_iter().filter(|r| asks(r).safe_to_file).collect(),
            Brief::Topic(copies) => copies
                .iter()
                .filter_map(|copy| {
                    rows.iter().find(|r| {
                        number(r, "message_key") == copy.key.0
                            && number(r, "uid") == copy.uid
                            && text(r, "folder") == Some(copy.folder.as_str())
                    })
                })
                .cloned()
                .collect(),
        };
        let zone = &*self.zone;
        Ok(chosen.into_iter().map(|row| HeldRow { when: rel_time(text(&row, "date_iso"), now, zone), row }).collect())
    }
}

/// One of the brief's lists: what needs you, what is safe to file, or a topic the brief named, by the copies it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Brief {
    NeedsYou,
    SafeToFile,
    Topic(Vec<MessageCopy>),
}

/// A link that opens the message in its provider's own web client, else the account's webmail, else ""
/// (`ProviderProfile.deep_link`). Proton's can only search by subject.
pub fn deep_link(r: &Row, webmail: Option<&str>) -> String {
    let account = text(r, "account").unwrap_or_default();
    let id = mm_kernel::text::strip(text(r, "message_id").unwrap_or_default()).trim_matches(['<', '>']);
    match text(r, "kind") {
        Some("gmail") if !id.is_empty() => {
            format!("https://mail.google.com/mail/u/?authuser={}#search/rfc822msgid:{}", quote(account), quote(id))
        }
        Some("proton") => {
            let subject: String = text(r, "subject").unwrap_or_default().chars().take(64).collect();
            format!("https://mail.proton.me/u/0/almost-all-mail#keyword={}", quote(&subject))
        }
        _ => webmail.unwrap_or_default().to_owned(),
    }
}

/// `text` percent-encoded: every byte of its UTF-8 but letters, digits, `_.-~` and `/` as `%XX`.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The sync as it stands before any has run: no account's state, and the whole one idle.
#[derive(Debug, Default)]
pub struct NotSyncing;

impl SyncStatus for NotSyncing {
    fn status(&self) -> Value {
        json!({})
    }

    fn sync(&self) -> Value {
        json!({"running": false, "last": null, "result": "idle"})
    }
}
