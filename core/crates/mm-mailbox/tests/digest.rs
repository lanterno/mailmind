//! What `/api/digest` names as the accounts: the configured ones, in the config's order, whether or not any of their
//! mail is stored, so an account whose Inbox was filed empty, or whose first sync hasn't ended, keeps its place on the
//! rail.

use std::sync::Arc;

use mm_kernel::MessageCopy;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::zone::Utc;
use mm_mailbox::digest::{Brief, Digest, NotSyncing};
use mm_mailbox::ports::{AccountBook, AiStatus, DigestReads, Faces, Row};
use serde_json::{Value, json};

const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";
const CY: &str = "cy@example.test";

/// The accounts the config names, in its order.
#[derive(Debug)]
struct Configured(Vec<&'static str>);

impl AccountBook for Configured {
    fn emails(&self) -> Result<Vec<String>, Fault> {
        Ok(self.0.iter().map(|e| (*e).to_owned()).collect())
    }

    fn faces(&self) -> Result<Faces, Fault> {
        Ok(Faces::default())
    }
}

/// A database with no mail in it.
#[derive(Debug)]
struct NoMail;

impl DigestReads for NoMail {
    fn digest(&self, _limit: i64) -> Result<Vec<Row>, Fault> {
        Ok(Vec::new())
    }

    fn stored_counts(&self) -> Result<Vec<(&'static str, i64)>, Fault> {
        Ok(Vec::new())
    }
}

#[derive(Debug)]
struct AiOff;

impl AiStatus for AiOff {
    fn report(&self) -> Result<Value, Fault> {
        Ok(json!({"engine": "none"}))
    }
}

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_577_600_000_000)
    }
}

fn digest(accounts: Vec<&'static str>) -> Value {
    let digest = Digest::new(
        Arc::new(Configured(accounts)),
        Arc::new(NoMail),
        Arc::new(NotSyncing),
        Arc::new(AiOff),
        "full",
        Arc::new(Frozen),
        Arc::new(Utc),
    );
    digest.answer().expect("the digest")
}

#[test]
fn every_configured_account_is_named_though_none_of_its_mail_is_stored() {
    let answer = digest(vec![ADA, BEA]);
    assert_eq!(answer["accounts"], json!([ADA, BEA]), "a fresh database, or every Inbox filed empty");
    assert_eq!(answer["send_accounts"], json!([ADA, BEA]));
}

#[test]
fn the_accounts_come_in_the_configs_order() {
    assert_eq!(digest(vec![CY, ADA, BEA])["accounts"], json!([CY, ADA, BEA]), "as Settings lists them, not by name");
}

#[test]
fn with_no_account_configured_none_is_named() {
    assert_eq!(digest(vec![])["accounts"], json!([]));
}

/// The digest's rows as the store reads them: Ada's Inbox, the most important first, then the newest.
#[derive(Debug)]
struct Kept(Vec<Row>);

impl DigestReads for Kept {
    fn digest(&self, _limit: i64) -> Result<Vec<Row>, Fault> {
        Ok(self.0.clone())
    }

    fn stored_counts(&self) -> Result<Vec<(&'static str, i64)>, Fault> {
        Ok(Vec::new())
    }
}

/// A copy in Ada's Inbox, by its key, in conversation `thread`, as weighty as `importance` says, with a next step or
/// none, of `category`.
fn kept(key: i64, thread: Option<&str>, importance: i64, action: &str, category: &str) -> mm_mailbox::ports::Row {
    let row = json!({
        "message_key": key, "uid": key + 100, "account": ADA, "folder": "INBOX", "thread_id": thread,
        "date_iso": "2026-11-01T12:00:00+00:00", "importance": importance, "action": action, "category": category,
        "is_junk": 0,
    });
    serde_json::from_value(row).expect("a row of columns")
}

fn listed(rows: Vec<mm_mailbox::ports::Row>, brief: &Brief) -> Vec<(i64, String)> {
    let digest = Digest::new(
        Arc::new(Configured(vec![ADA])),
        Arc::new(Kept(rows)),
        Arc::new(NotSyncing),
        Arc::new(AiOff),
        "full",
        Arc::new(Frozen),
        Arc::new(Utc),
    );
    let held = digest.list(brief).expect("the brief's list");
    held.into_iter().map(|h| (h.row["message_key"].as_i64().expect("a key"), h.when)).collect()
}

fn keys(listed: Vec<(i64, String)>) -> Vec<i64> {
    listed.into_iter().map(|(key, _)| key).collect()
}

#[test]
fn what_needs_you_lists_a_conversation_once_by_its_weightiest_message_the_weightiest_first() {
    let rows = vec![
        kept(1, Some("t1"), 4, "Confirm the table", "info"),
        kept(2, Some("t1"), 5, "Say which day", "info"),
        kept(3, None, 4, "", "action-needed"),
        kept(4, Some("t2"), 4, "Answer the invite", "info"),
        kept(5, Some("t3"), 2, "", "info"),
    ];
    assert_eq!(keys(listed(rows, &Brief::NeedsYou)), vec![2, 4, 3], "the newest of the equally weighty first");
}

#[test]
fn what_is_safe_to_file_lists_only_what_asks_nothing_of_you() {
    let rows = vec![
        kept(1, Some("t1"), 2, "", "info"),
        kept(2, Some("t2"), 2, "Read it", "info"),
        kept(3, Some("t3"), 4, "", "info"),
        kept(4, Some("t4"), 1, "", "other"),
    ];
    assert_eq!(keys(listed(rows, &Brief::SafeToFile)), vec![1, 4]);
}

#[test]
fn a_topic_lists_the_copies_the_brief_named_in_its_order_but_those_the_digest_no_longer_holds() {
    let rows = vec![kept(1, Some("t1"), 2, "", "info"), kept(2, Some("t2"), 3, "", "info")];
    let topic = Brief::Topic(vec![
        MessageCopy::new(2, "INBOX", 102),
        MessageCopy::new(9, "INBOX", 109),
        MessageCopy::new(1, "Archive", 101),
        MessageCopy::new(1, "INBOX", 101),
    ]);
    let got = listed(rows, &topic);
    assert_eq!(keys(got.clone()), vec![2, 1], "one it no longer holds, or a copy of another folder, is left out");
    assert!(got.iter().all(|(_, when)| !when.is_empty()), "each says when it came, as the digest's items do");
}
