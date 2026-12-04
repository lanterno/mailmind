//! The senders whose images load without asking: what names one, what is read back of those kept, what a change makes
//! of them, and the use case over a store in memory.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Kind};
use mm_mailbox::image_senders::{ImageSenders, MAX_ADDRESS, NOT_AN_ADDRESS, address_of, allowed, changed, clean};
use mm_mailbox::ports::ImageSendersStore;
use serde_json::{Map, Value, json};

const LIN: &str = "lin@example.test";
const NOOR: &str = "noor@studio.example.test";

#[derive(Debug, Default)]
struct Kept {
    value: Mutex<Option<Value>>,
    reads: Mutex<usize>,
    writes: Mutex<usize>,
}

impl Kept {
    fn holding(value: Value) -> Arc<Kept> {
        Arc::new(Kept { value: Mutex::new(Some(value)), ..Kept::default() })
    }

    fn now(&self) -> Option<Value> {
        self.value.lock().unwrap().clone()
    }
}

impl ImageSendersStore for Kept {
    fn read(&self) -> Result<Option<Value>, Fault> {
        *self.reads.lock().unwrap() += 1;
        Ok(self.now())
    }

    fn change(&self, change: &mut dyn FnMut(Option<Value>) -> Option<Value>) -> Result<(), Fault> {
        let mut value = self.value.lock().unwrap();
        if let Some(after) = change(value.clone()) {
            *value = Some(after);
            *self.writes.lock().unwrap() += 1;
        }
        Ok(())
    }
}

fn asked(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

/// What a refusal said, which must be a `Refused` saying nothing else.
fn refusal(failure: Failure) -> String {
    match failure {
        Failure::Problem(p) if p.kind == Kind::Refused && p.more.is_empty() => p.said,
        other => panic!("{other:?}"),
    }
}

fn owned(addresses: &[&str]) -> Vec<String> {
    addresses.iter().map(|a| (*a).to_owned()).collect()
}

/// An address as long as one may run.
fn longest() -> String {
    format!("{}@example.test", "a".repeat(MAX_ADDRESS - "@example.test".len()))
}

#[test]
fn an_address_reads_however_it_was_typed() {
    for (typed, address) in [
        (LIN, LIN),
        ("  Lin@Example.TEST \n", LIN),
        ("LIN@EXAMPLE.TEST", LIN),
        ("root@localhost", "root@localhost"),
        ("lin+fabric@example.test", "lin+fabric@example.test"),
        ("o'neil@example.test", "o'neil@example.test"),
        ("Zo\u{eb}@Example.test", "zo\u{eb}@example.test"),
    ] {
        assert_eq!(address_of(Some(&json!(typed))).as_deref(), Some(address), "{typed:?}");
    }
    assert_eq!(address_of(Some(&json!(longest().to_uppercase()))), Some(longest()));
}

#[test]
fn what_isnt_one_address_names_none() {
    for typed in [
        "",
        " ",
        "lin",
        "example.test",
        "@example.test",
        "lin@",
        "lin@@example.test",
        "lin@example.test, noor@example.test",
        "Lin Mori <lin@example.test>",
        "<lin@example.test>",
        "lin @example.test",
        "lin@exam ple.test",
        "lin@example..test",
        "lin@.example.test",
        "lin@example.test.",
        "lin@example.test;",
        "\"lin\"@example.test",
        "lin\u{0}@example.test",
        "lin@example.test\u{7f}",
        "lin\u{a0}mori@example.test",
    ] {
        assert_eq!(address_of(Some(&json!(typed))), None, "{typed:?}");
    }
    assert_eq!(address_of(Some(&json!(format!("a{}", longest())))), None);
    for typed in [json!(null), json!(5), json!(true), json!([LIN]), json!({"address": LIN})] {
        assert_eq!(address_of(Some(&typed)), None, "{typed}");
    }
    assert_eq!(address_of(None), None);
}

#[test]
fn what_was_kept_is_read_in_order_once_each_and_only_as_far_as_it_holds_addresses() {
    assert_eq!(clean(Some(&json!([NOOR, " LIN@example.test", LIN, 5, "nobody"]))), owned(&[LIN, NOOR]));
    for raw in [json!(null), json!(5), json!(LIN), json!({LIN: true}), json!([null, 5, "lin", [], {}, "a@b c"])] {
        assert!(clean(Some(&raw)).is_empty(), "{raw}");
    }
    assert!(clean(None).is_empty());
}

#[test]
fn a_sender_may_load_images_only_if_its_own_address_is_kept() {
    let kept = owned(&[LIN]);
    for from_addr in [LIN, "Lin@Example.Test", "  lin@example.test  "] {
        assert!(allowed(&kept, Some(from_addr)), "{from_addr:?}");
    }
    for from_addr in [NOOR, "lin@example.test.evil.test", "mallory+lin@example.test", "", "   "] {
        assert!(!allowed(&kept, Some(from_addr)), "{from_addr:?}");
    }
    assert!(!allowed(&kept, None));
    assert!(!allowed(&[], Some(LIN)) && !allowed(&[], None));
}

#[test]
fn a_change_gives_those_kept_in_order_or_says_it_changes_nothing() {
    assert_eq!(changed(&[], NOOR, true), Some(owned(&[NOOR])));
    assert_eq!(changed(&owned(&[NOOR]), LIN, true), Some(owned(&[LIN, NOOR])));
    assert_eq!(changed(&owned(&[LIN, NOOR]), LIN, false), Some(owned(&[NOOR])));
    assert_eq!(changed(&owned(&[LIN]), LIN, true), None);
    assert_eq!(changed(&owned(&[LIN]), NOOR, false), None);
    assert_eq!(changed(&[], LIN, false), None);
}

#[test]
fn allowed_a_sender_may_and_let_go_it_may_not() {
    let kept = Arc::new(Kept::default());
    let senders = ImageSenders::new(kept.clone());
    assert!(!senders.allowed(Some(LIN)).unwrap());
    let answer = senders.change(&asked(json!({"address": " Lin@Example.TEST ", "allow": true}))).unwrap();
    assert_eq!(answer, json!({"ok": true, "address": LIN, "allow": true}));
    senders.change(&asked(json!({"address": NOOR, "allow": true}))).unwrap();
    assert_eq!(kept.now(), Some(json!([LIN, NOOR])));
    assert!(senders.allowed(Some(LIN)).unwrap() && senders.allowed(Some("LIN@EXAMPLE.TEST")).unwrap());
    assert!(!senders.allowed(Some("ivo@example.test")).unwrap());
    let answer = senders.change(&asked(json!({"address": "LIN@example.test", "allow": false}))).unwrap();
    assert_eq!(answer, json!({"ok": true, "address": LIN, "allow": false}));
    assert_eq!(kept.now(), Some(json!([NOOR])));
    assert!(!senders.allowed(Some(LIN)).unwrap() && senders.allowed(Some(NOOR)).unwrap());
}

#[test]
fn saying_the_same_again_answers_the_same_and_writes_nothing() {
    let kept = Arc::new(Kept::default());
    let senders = ImageSenders::new(kept.clone());
    let never = senders.change(&asked(json!({"address": LIN, "allow": false}))).unwrap();
    assert_eq!(never, json!({"ok": true, "address": LIN, "allow": false}));
    assert_eq!((*kept.writes.lock().unwrap(), kept.now()), (0, None));
    let first = senders.change(&asked(json!({"address": LIN, "allow": true}))).unwrap();
    let again = senders.change(&asked(json!({"address": LIN, "allow": true}))).unwrap();
    assert_eq!(first, again);
    assert_eq!(*kept.writes.lock().unwrap(), 1);
}

#[test]
fn what_isnt_an_address_is_refused_in_words_that_never_hold_it_and_nothing_is_written() {
    let kept = Kept::holding(json!([LIN]));
    let senders = ImageSenders::new(kept.clone());
    assert_eq!(NOT_AN_ADDRESS, "Images are always shown for one address, such as name@example.com.");
    for address in [
        json!("lin"),
        json!("example.test"),
        json!("Lin Mori <lin@example.test>"),
        json!("lin@example.test, noor@example.test"),
        json!("heron-quartz not an address"),
        json!(""),
        json!(null),
        json!(5),
    ] {
        for allow in [true, false] {
            let refused = senders.change(&asked(json!({"address": address, "allow": allow}))).unwrap_err();
            assert_eq!(refusal(refused), NOT_AN_ADDRESS, "{address}");
        }
    }
    let refused = senders.change(&asked(json!({"allow": true}))).unwrap_err();
    assert_eq!(refusal(refused), NOT_AN_ADDRESS);
    assert_eq!((*kept.writes.lock().unwrap(), kept.now()), (0, Some(json!([LIN]))));
}

#[test]
fn without_a_true_or_false_it_is_a_bad_request() {
    let kept = Arc::new(Kept::default());
    let senders = ImageSenders::new(kept.clone());
    for body in [
        json!({"address": LIN}),
        json!({"address": LIN, "allow": null}),
        json!({"address": LIN, "allow": "yes"}),
        json!({"address": LIN, "allow": 1}),
    ] {
        assert_eq!(refusal(senders.change(&asked(body)).unwrap_err()), "bad request");
    }
    assert_eq!((*kept.writes.lock().unwrap(), kept.now()), (0, None));
}

#[test]
fn those_kept_are_listed_in_order_as_far_as_they_hold_addresses_and_one_let_go_leaves_the_list() {
    assert_eq!(ImageSenders::new(Arc::new(Kept::default())).listing().unwrap(), json!({"senders": []}));
    let kept = Kept::holding(json!([NOOR, "LIN@example.test", "not one", 7, NOOR]));
    let senders = ImageSenders::new(kept.clone());
    assert_eq!(senders.listing().unwrap(), json!({"senders": [LIN, NOOR]}));
    senders.change(&asked(json!({"address": NOOR, "allow": false}))).unwrap();
    assert_eq!(senders.listing().unwrap(), json!({"senders": [LIN]}));
    assert_eq!(ImageSenders::new(Kept::holding(json!({"not": "a list"}))).listing().unwrap(), json!({"senders": []}));
}

#[test]
fn a_message_with_no_sender_asks_nothing_of_the_store() {
    let kept = Kept::holding(json!([LIN]));
    let senders = ImageSenders::new(kept.clone());
    assert!(!senders.allowed(None).unwrap() && !senders.allowed(Some("")).unwrap());
    assert_eq!(*kept.reads.lock().unwrap(), 0);
    assert!(senders.allowed(Some(LIN)).unwrap());
    assert_eq!(*kept.reads.lock().unwrap(), 1);
}

#[test]
fn what_was_kept_by_hand_is_read_as_far_as_it_holds_addresses() {
    let kept = Kept::holding(json!(["LIN@example.test", "not one", 7]));
    let senders = ImageSenders::new(kept.clone());
    assert!(senders.allowed(Some(LIN)).unwrap() && !senders.allowed(Some(NOOR)).unwrap());
    senders.change(&asked(json!({"address": NOOR, "allow": true}))).unwrap();
    assert_eq!(kept.now(), Some(json!([LIN, NOOR])));
    let nothing = Kept::holding(json!({"not": "a list"}));
    assert!(!ImageSenders::new(nothing).allowed(Some(LIN)).unwrap());
}
