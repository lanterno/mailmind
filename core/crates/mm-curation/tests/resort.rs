//! Stored mail sorted again once under a newer classifier (#20): what a stored row says of its List headers, what the
//! classifier makes of it now, and the one-time run over every row, on a fake store. Mail a rule decides, and mail whose
//! List headers the store can't say and would read otherwise with them, is left as it was judged.

#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use mm_curation::classifier::{Bucket, VERSION, classify, listed_by_reason};
use mm_curation::ports::{Classified, Reclassified, Resorting, RuleBook};
use mm_curation::resort::{BATCH, listed, once, resorted};
use mm_curation::rulebook::Rules;
use mm_curation::rules::RuleSets;
use mm_kernel::errors::{Failure, Fault};

const PROTECTED: (&str, &str) = ("personal/protected", "government/education/medical/financial domain");
const SPAM: (&str, &str) = ("spam/scam", "fraud/MLM pattern");
const UNCLASSIFIED: &str = "unclassified \u{2014} review";

/// A stored row from `from` with `subject`, sorted as `was` (bucket, reason), whose List-Unsubscribe ingest read as
/// `method` (None for a row from before that was kept).
fn row(pk: i64, from: &str, subject: &str, was: (&str, &str), method: Option<&str>) -> Classified {
    Classified {
        pk,
        from_addr: Some(from.to_owned()),
        from_name: Some(String::new()),
        subject: Some(subject.to_owned()),
        bucket: Some(was.0.to_owned()),
        reason: Some(was.1.to_owned()),
        list_unsub_method: method.map(str::to_owned),
        list_unsub_raw: None,
    }
}

fn none() -> RuleSets {
    RuleSets::default()
}

// -- what a stored row says of its List headers ------------------------------------------------------------------

#[test]
fn a_rows_list_headers_are_what_its_reason_or_its_kept_way_out_says() {
    let mut r =
        row(1, "lin@news.example.test", "hi", ("marketing/newsletter", "List-Unsubscribe header"), Some("none"));
    assert_eq!(listed(&r), Some(true), "the reason says so, a List-ID alone");
    r.reason = Some("person on a personal mailbox".into());
    r.list_unsub_method = None;
    assert_eq!(listed(&r), Some(false), "past the list check");
    r.reason = Some(PROTECTED.1.into());
    assert_eq!(listed(&r), None, "decided before the list check, and nothing kept");
    r.list_unsub_method = Some("none".into());
    assert_eq!(listed(&r), Some(false), "ingest read no List-Unsubscribe");
    r.list_unsub_method = Some("one-click".into());
    assert_eq!(listed(&r), Some(true));
    r.list_unsub_method = None;
    r.list_unsub_raw = Some("<mailto:u@example.test>".into());
    assert_eq!(listed(&r), Some(true));
}

#[test]
fn what_a_reason_says_of_list_headers_is_what_the_classifier_read() {
    // Each verdict's reason, read back, says what the classifier was given, or nothing.
    let messages = [
        ("lin@gmail.com", "Lunch?"),
        ("lin@gmail.com", "Re: the club's trip"),
        ("news@shop.example.test", "Sale"),
        ("noreply@service.example.test", "Your code"),
        ("lin@mail.sendgrid.net", "hi"),
        ("lin@em.shop.example.test", "hi"),
        ("orders@shop.example.test", "Your receipt"),
        ("lin@cityhospital.example", "hi"),
        ("lin@gmail.com", "Matrixforall"),
        ("lin@studio.example.test", "hi"),
        ("support@studio.example.test", "Re: your ticket"),
    ];
    for (from, subject) in messages {
        for given in [false, true] {
            let said = classify(from, subject, "", given, &none());
            let read = listed_by_reason(Some(&said.reason));
            assert!(read.is_none_or(|read| read == given), "{from} {subject:?} {given}: {}", said.reason);
        }
    }
    assert_eq!(listed_by_reason(None), None);
    assert_eq!(listed_by_reason(Some("kept by rule (sender)")), None);
}

// -- what the classifier makes of a stored row now ---------------------------------------------------------------

#[test]
fn mail_sorted_under_a_pattern_inside_a_longer_word_is_sorted_as_it_is_read_now() {
    // A hospitality business isn't a hospital, nor a recycler fraud.
    let hotel = row(1, "lin@grand-hospitality.example", "hi", PROTECTED, Some("none"));
    let said = resorted(&hotel, &none()).unwrap();
    assert_eq!((said.pk, said.bucket, said.reason.as_str()), (1, Bucket::Personal.name(), UNCLASSIFIED));
    assert!(!said.is_junk);
    let recycler = row(2, "lin@gmail.com", "a recycler", SPAM, Some("none"));
    let said = resorted(&recycler, &none()).unwrap();
    assert_eq!(
        (said.bucket, said.reason.as_str(), said.is_junk),
        (Bucket::Personal.name(), "person on a personal mailbox", false)
    );
}

#[test]
fn mail_the_classifier_makes_the_same_of_is_left_alone() {
    let hospital = row(1, "lin@cityhospital.example", "hi", PROTECTED, Some("none"));
    assert_eq!(resorted(&hospital, &none()), None);
    let fraud = row(2, "lin@gmail.com", "Matrixforall", SPAM, None);
    assert_eq!(resorted(&fraud, &none()), None, "decided before the list check: listed or not, the same");
}

#[test]
fn mail_a_rule_decides_is_the_screeners_to_sort() {
    let kept =
        row(1, "lin@grand-hospitality.example", "hi", ("personal/protected", "kept by rule (sender)"), Some("none"));
    assert_eq!(resorted(&kept, &none()), None, "sorted by a rule before");
    let mut rules = Rules::default();
    rules.add("grand-hospitality.example", "block");
    let blocked_now = row(2, "lin@grand-hospitality.example", "hi", PROTECTED, Some("none"));
    assert_eq!(resorted(&blocked_now, &rules.sets()), None, "a rule decides it now");
}

#[test]
fn mail_whose_list_headers_the_store_cant_say_is_left_where_they_would_decide() {
    // Sorted before the list check, from before ingest kept the way out: with List headers it would be a newsletter's,
    // without them unclassified, and the store can't say which.
    let unknown = row(1, "lin@grand-hospitality.example", "hi", PROTECTED, None);
    assert_eq!(listed(&unknown), None);
    assert_eq!(resorted(&unknown, &none()), None);
}

// -- the one-time run ----------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Stored {
    rows: Mutex<Vec<Classified>>,
    version: Mutex<Option<i64>>,
    blocks: Mutex<usize>,
    fail: bool,
}

impl Resorting for Stored {
    fn sorted_under(&self) -> Result<i64, Fault> {
        Ok(self.version.lock().unwrap().unwrap_or(1))
    }

    fn resort(
        &self,
        after: i64,
        limit: usize,
        sort: &dyn Fn(&Classified) -> Option<Reclassified>,
    ) -> Result<Option<(i64, usize)>, Fault> {
        if self.fail {
            return Err(Fault::new("Locked"));
        }
        *self.blocks.lock().unwrap() += 1;
        let mut rows = self.rows.lock().unwrap();
        let batch: Vec<&mut Classified> = rows.iter_mut().filter(|r| r.pk > after).take(limit).collect();
        let Some(last) = batch.last().map(|r| r.pk) else { return Ok(None) };
        let mut changed = 0;
        for r in batch {
            if let Some(said) = sort(r) {
                r.bucket = Some(said.bucket.to_owned());
                r.reason = Some(said.reason);
                changed += 1;
            }
        }
        Ok(Some((last, changed)))
    }

    fn sorted(&self, version: i64) -> Result<(), Fault> {
        *self.version.lock().unwrap() = Some(version);
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Book(Rules);

impl RuleBook for Book {
    fn load(&self) -> Result<Rules, Fault> {
        Ok(self.0.clone())
    }

    fn change(&self, _apply: &mut dyn FnMut(&mut Rules) -> Result<(), Failure>) -> Result<(), Failure> {
        unreachable!("sorting again changes no rule")
    }
}

#[test]
fn a_database_sorted_under_an_older_classifier_is_sorted_again_once_in_batches() {
    let mut rows: Vec<Classified> = (1..=i64::try_from(BATCH).unwrap() + 1)
        .map(|pk| row(pk, "lin@cityhospital.example", "hi", PROTECTED, Some("none")))
        .collect();
    rows.push(row(9001, "lin@grand-hospitality.example", "hi", PROTECTED, Some("none")));
    rows.push(row(9002, "lin@gmail.com", "a recycler", SPAM, Some("none")));
    let stored = Stored { rows: Mutex::new(rows), ..Stored::default() };
    assert_eq!(once(&stored, &Book::default()).unwrap(), Some(2), "how many changed bucket");
    assert_eq!(*stored.version.lock().unwrap(), Some(VERSION));
    assert_eq!(*stored.blocks.lock().unwrap(), 3, "two batches, then none left");
    let moved: Vec<_> = stored.rows.lock().unwrap().iter().filter(|r| r.pk > 9000).map(|r| r.bucket.clone()).collect();
    assert_eq!(moved, [Some(Bucket::Personal.name().to_owned()), Some(Bucket::Personal.name().to_owned())]);

    // Once: the next start finds it sorted under this classifier, and reads nothing.
    assert_eq!(once(&stored, &Book::default()).unwrap(), None);
    assert_eq!(*stored.blocks.lock().unwrap(), 3);
}

#[test]
fn a_run_that_fails_leaves_the_version_so_the_next_start_sorts_again() {
    let stored = Stored { fail: true, ..Stored::default() };
    assert!(once(&stored, &Book::default()).is_err());
    assert_eq!(*stored.version.lock().unwrap(), None);
}

#[test]
fn a_database_with_nothing_stored_is_sorted_under_this_classifier_at_once() {
    let stored = Stored::default();
    assert_eq!(once(&stored, &Book::default()).unwrap(), Some(0));
    assert_eq!(*stored.version.lock().unwrap(), Some(VERSION));
}
