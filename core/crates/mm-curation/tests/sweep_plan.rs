//! A sweep's stored plan: how an inbox falls into buckets, and the rules it reads again.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use mm_curation::classifier::Bucket;
use mm_curation::ports::{RuleBook, Stored, StoredInbox};
use mm_curation::rulebook::Rules;
use mm_curation::rules::RuleSets;
use mm_curation::sweep_plan::{self, StoredPlans};
use mm_kernel::errors::{Failure, Fault};
use serde_json::{Value, json};

fn from(addr: &str) -> Stored {
    Stored { from_addr: Some(addr.into()), subject: Some("Lunch on Friday?".into()), ..Stored::default() }
}

#[test]
fn a_tally_counts_each_bucket_and_what_is_junk() {
    let tally = sweep_plan::tally([Bucket::Personal, Bucket::Spam, Bucket::Personal, Bucket::Marketing]);
    assert_eq!(tally["in_inbox"], json!(4));
    assert_eq!(tally["by_bucket"], json!({"other/personal-ish": 2, "spam/scam": 1, "newsletters/marketing": 1}));
    assert_eq!(tally["junk"], json!(2));
    assert_eq!(tally["keep"], json!(2));
}

#[test]
fn an_empty_inbox_tallies_to_nothing() {
    let tally = sweep_plan::tally(Vec::new());
    assert_eq!((&tally["in_inbox"], &tally["junk"], &tally["keep"]), (&json!(0), &json!(0), &json!(0)));
    assert_eq!(tally["by_bucket"], json!({}));
}

#[test]
fn a_stored_message_is_judged_by_its_sender_whatever_its_case() {
    let kept = RuleSets::new(vec!["news@loom.example.test".to_owned()], vec![], vec![], vec![]);
    assert_eq!(sweep_plan::stored_bucket(&from("News@Loom.Example.TEST"), &kept), Bucket::Protected);
}

#[test]
fn a_stored_message_ingest_found_listed_counts_as_a_list_s() {
    let rules = RuleSets::default();
    let plain = sweep_plan::stored_bucket(&from("hello@cafe.example.test"), &rules);
    let unsubscribable =
        Stored { list_unsub_raw: Some("<https://cafe.example.test/u>".into()), ..from("hello@cafe.example.test") };
    let marketed = Stored { bucket: Some("newsletters/marketing".into()), ..from("hello@cafe.example.test") };
    let blank = Stored { list_unsub_raw: Some(String::new()), ..from("hello@cafe.example.test") };
    assert_eq!(plain, Bucket::Personal);
    assert_eq!(sweep_plan::stored_bucket(&unsubscribable, &rules), Bucket::Marketing);
    assert_eq!(sweep_plan::stored_bucket(&marketed, &rules), Bucket::Marketing);
    assert_eq!(sweep_plan::stored_bucket(&blank, &rules), Bucket::Personal);
}

#[test]
fn a_stored_message_with_nothing_said_is_judged_all_the_same() {
    assert!(!sweep_plan::stored_bucket(&Stored::default(), &RuleSets::default()).is_junk());
}

#[test]
fn the_buckets_are_listed_with_whether_each_is_junk() {
    let listed = sweep_plan::buckets();
    let junk: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["is_junk"] == json!(true))
        .map(|b| b["name"].as_str().unwrap())
        .collect();
    assert_eq!(listed.as_array().unwrap().len(), 7);
    assert_eq!(junk, ["spam/scam", "blocked", "newsletters/marketing", "automated-notifications"]);
}

#[derive(Debug)]
struct Inbox(Vec<Stored>);

impl StoredInbox for Inbox {
    fn stored_inboxes(&self, accounts: &[&str]) -> Result<Vec<Vec<Stored>>, Fault> {
        Ok(accounts.iter().map(|a| if *a == "ada@example.test" { self.0.clone() } else { Vec::new() }).collect())
    }
}

#[derive(Debug)]
struct Book(Option<Value>);

/// A rule book kept as the store keeps one: none is the empty book, and a document that isn't rules fails.
impl RuleBook for Book {
    fn load(&self) -> Result<Rules, Fault> {
        match &self.0 {
            None => Ok(Rules::default()),
            Some(document) => Rules::normalized(document).ok_or(Fault::new("MalformedRules")),
        }
    }

    fn change(&self, _apply: &mut dyn FnMut(&mut Rules) -> Result<(), Failure>) -> Result<(), Failure> {
        unreachable!("a plan changes no rule")
    }
}

fn plans(rules: Option<Value>) -> StoredPlans {
    StoredPlans::new(Arc::new(Inbox(vec![from("lin@example.test"), from("lin@example.test")])), Arc::new(Book(rules)))
}

const ADA: (&str, &str) = ("ada@example.test", "imap");

#[test]
fn each_plan_names_its_account_its_kind_and_no_error_in_the_order_asked() {
    let found = plans(None).plans_stored(&[("bea@example.test", "proton"), ADA]).unwrap();
    assert_eq!(found.len(), 2);
    let (bea, ada) = (&found[0], &found[1]);
    assert_eq!(ada.len(), 8);
    assert_eq!(
        (&ada["account"], &ada["kind"], &ada["error"]),
        (&json!("ada@example.test"), &json!("imap"), &Value::Null)
    );
    assert_eq!(ada["by_bucket"], json!({"other/personal-ish": 2}));
    assert_eq!(
        (&bea["account"], &bea["kind"], &bea["in_inbox"]),
        (&json!("bea@example.test"), &json!("proton"), &json!(0))
    );
    assert!(plans(None).plans_stored(&[]).unwrap().is_empty());
}

#[test]
fn a_plan_reads_the_rules_as_they_stand() {
    let found = plans(Some(json!({"block_senders": ["LIN@example.test"]}))).plans_stored(&[ADA]).unwrap();
    assert_eq!(found[0]["by_bucket"], json!({"blocked": 2}));
    assert_eq!((&found[0]["junk"], &found[0]["keep"]), (&json!(2), &json!(0)));
}

#[test]
fn a_rule_book_that_isnt_one_fails_the_plan() {
    let failed = plans(Some(json!({"keep_senders": 1}))).plans_stored(&[ADA]).unwrap_err();
    assert_eq!(failed.class, "MalformedRules");
}

#[test]
fn a_plan_counts_as_sweepable_the_junk_someone_read_and_no_one_starred() {
    let listed = |seen, flagged| Stored {
        list_unsub_raw: Some("<https://loom.example.test/u>".into()),
        seen,
        flagged,
        ..from("news@loom.example.test")
    };
    let inbox = vec![
        listed(true, false),
        listed(true, false),
        listed(false, false),
        listed(true, true),
        Stored { seen: true, ..from("lin@example.test") },
    ];
    let found = StoredPlans::new(Arc::new(Inbox(inbox)), Arc::new(Book(None))).plans_stored(&[ADA]).unwrap();
    assert_eq!((&found[0]["junk"], &found[0]["keep"], &found[0]["sweepable"]), (&json!(4), &json!(1), &json!(2)));
}
