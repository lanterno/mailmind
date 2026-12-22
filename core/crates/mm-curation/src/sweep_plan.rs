//! What a sweep would take, worked out from mail already stored: how an inbox falls into buckets and which of it is
//! junk. No server is asked, so the Curate drawer's counts are instant; a sweep still reads the inbox live before it
//! moves anything.

use std::sync::Arc;

use mm_kernel::errors::Fault;
use serde_json::{Map, Value, json};

use crate::classifier::{self, Bucket};
use crate::ports::{RuleBook, Stored, StoredInbox};
use crate::rules::RuleSets;
use crate::text;

/// Whether a stored message came from a list, as a sweep reads its List headers live. The store keeps no List header:
/// what ingest saw of them shows in the bucket it gave, or in the way out it kept.
pub fn listed(row: &Stored) -> bool {
    row.bucket.as_deref() == Some(Bucket::Marketing.name())
        || row.list_unsub_raw.as_deref().is_some_and(|raw| !raw.is_empty())
}

/// The bucket of a stored message, as a live sweep would judge it: the rules come first, so a rule made since ingest
/// still wins.
pub fn stored_bucket(row: &Stored, rules: &RuleSets) -> Bucket {
    let addr = text::lower(row.from_addr.as_deref().unwrap_or_default()).into_owned();
    let subject = row.subject.as_deref().unwrap_or_default();
    let name = row.from_name.as_deref().unwrap_or_default();
    classifier::classify(&addr, subject, name, listed(row), rules).bucket
}

/// How an inbox falls, from each message's bucket: `in_inbox`, `by_bucket` (the buckets holding mail, in the order
/// they first came), `junk` and `keep`.
pub fn tally(mail: impl IntoIterator<Item = Bucket>) -> Map<String, Value> {
    let mut by: Vec<(Bucket, usize)> = Vec::new();
    for bucket in mail {
        match by.iter_mut().find(|(b, _)| *b == bucket) {
            Some((_, n)) => *n += 1,
            None => by.push((bucket, 1)),
        }
    }
    let in_inbox: usize = by.iter().map(|(_, n)| n).sum();
    let junk: usize = by.iter().filter(|(b, _)| b.is_junk()).map(|(_, n)| n).sum();
    let by_bucket: Map<String, Value> = by.iter().map(|(b, n)| (b.name().to_owned(), json!(n))).collect();
    let mut out = Map::new();
    out.insert("in_inbox".into(), json!(in_inbox));
    out.insert("by_bucket".into(), Value::Object(by_bucket));
    out.insert("junk".into(), json!(junk));
    out.insert("keep".into(), json!(in_inbox - junk));
    out
}

/// Every bucket, and whether it is junk, in the order the Curate drawer lists them.
pub fn buckets() -> Value {
    Value::Array(Bucket::ALL.into_iter().map(|b| json!({"name": b.name(), "is_junk": b.is_junk()})).collect())
}

/// The stored twin of a sweep's plan.
#[derive(Debug)]
pub struct StoredPlans {
    inbox: Arc<dyn StoredInbox>,
    rules: Arc<dyn RuleBook>,
}

impl StoredPlans {
    pub fn new(inbox: Arc<dyn StoredInbox>, rules: Arc<dyn RuleBook>) -> StoredPlans {
        StoredPlans { inbox, rules }
    }

    /// What a sweep of each (account, kind)'s inbox would find, from its stored mail classified again with the rules
    /// as they stand: `account`, `kind`, the tally, `sweepable` and no `error`, in the order the accounts are named.
    /// `sweepable` is the junk a sweep would move now, as stored: what someone has read and no one starred. The rules
    /// are read once for them all.
    pub fn plans_stored(&self, accounts: &[(&str, &str)]) -> Result<Vec<Map<String, Value>>, Fault> {
        let named: Vec<&str> = accounts.iter().map(|(account, _)| *account).collect();
        let inboxes = self.inbox.stored_inboxes(&named)?;
        let sets = self.rules.load()?.sets();
        let plan = |(account, kind): &(&str, &str), rows: &[Stored]| {
            let mut plan = Map::new();
            plan.insert("account".into(), json!(account));
            plan.insert("kind".into(), json!(kind));
            let judged: Vec<Bucket> = rows.iter().map(|row| stored_bucket(row, &sets)).collect();
            let sweepable =
                rows.iter().zip(&judged).filter(|(row, bucket)| bucket.is_junk() && row.seen && !row.flagged).count();
            plan.extend(tally(judged));
            plan.insert("sweepable".into(), json!(sweepable));
            plan.insert("error".into(), Value::Null);
            plan
        };
        Ok(accounts.iter().zip(&inboxes).map(|(account, rows)| plan(account, rows)).collect())
    }
}
