//! The contract as JSON lines: what the browser's worker, the desktop shell and the daemon all speak.

#![allow(clippy::unwrap_used)]

use mm_app::wire::answer_line;
use mm_app::{DbKey, Session};
use mm_fixtures::FIXTURE_KEY_HEX;
use mm_store::Store;
use serde_json::{Value, json};

fn session() -> Session {
    let key = DbKey::from_hex(FIXTURE_KEY_HEX).unwrap();
    let mut store = Store::open_in_memory(&key).unwrap();
    store.create_list_tables().unwrap();
    store.add_messages(mm_fixtures::messages(120, 7)).unwrap();
    Session::over(store)
}

/// The line that answers `line`, read.
fn answer(session: &Session, line: &str) -> Value {
    serde_json::from_str(&answer_line(session, line)).unwrap()
}

const OPEN: &str =
    r#"{"id":1,"method":"open_list","params":{"list":{"kind":"inboxes"},"shown":{"first":0,"count":20}}}"#;

#[test]
fn opening_a_list_answers_its_view_and_its_first_rows() {
    let s = session();
    let opened = answer(&s, OPEN);
    assert_eq!(
        (&opened["id"], &opened["kind"], &opened["view"], &opened["sync"]),
        (&json!(1), &json!("opened"), &json!(1), &json!("done"))
    );
    let batch = &opened["batch"];
    assert_eq!((&batch["total"], &batch["held_first"], &batch["held_count"]), (&json!(120), &json!(0), &json!(100)));
    assert_eq!(batch["ranges"][0]["rows"].as_array().map(Vec::len), Some(100));
}

#[test]
fn a_window_is_answered_with_the_rows_the_shell_lacks_or_none() {
    let s = session();
    answer(&s, OPEN);
    let same = answer(&s, r#"{"id":2,"method":"show_rows","params":{"view":1,"shown":{"first":5,"count":20}}}"#);
    assert_eq!(same, json!({"id": 2, "kind": "served", "batch": null}));
    let next = answer(&s, r#"{"id":3,"method":"show_rows","params":{"view":1,"shown":{"first":60,"count":20}}}"#);
    assert_eq!((&next["kind"], &next["batch"]["held_count"]), (&json!("served"), &json!(120)));
    assert_eq!(next["batch"]["ranges"][0]["first"], json!(100));
}

#[test]
fn a_closed_view_is_not_there() {
    let s = session();
    answer(&s, OPEN);
    assert_eq!(answer(&s, r#"{"id":2,"method":"close_view","params":{"view":1}}"#), json!({"id": 2, "kind": "closed"}));
    let gone = json!({"id": 3, "kind": "refused", "refusal": {"kind": "not_found", "what": "this view"}});
    assert_eq!(answer(&s, r#"{"id":3,"method":"show_rows","params":{"view":1,"shown":{"first":0,"count":20}}}"#), gone);
}

#[test]
fn each_view_has_a_number_of_its_own() {
    let s = session();
    assert_eq!(answer(&s, OPEN)["view"], json!(1));
    answer(&s, r#"{"id":2,"method":"close_view","params":{"view":1}}"#);
    assert_eq!(answer(&s, OPEN)["view"], json!(2), "one let go is not another's");
}

#[test]
fn a_line_that_is_no_request_is_refused_under_its_id_without_echoing_it() {
    let s = session();
    let line = answer_line(&s, r#"{"id":9,"method":"read_everything","params":{"secret":"hunter2"}}"#);
    let refused: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        (&refused["id"], &refused["kind"], &refused["refusal"]["kind"]),
        (&json!(9), &json!("refused"), &json!("invalid"))
    );
    assert!(!line.contains("hunter2") && !line.contains("read_everything"));
}

#[test]
fn what_is_not_json_is_refused_under_id_0() {
    let s = session();
    let refused = answer(&s, "not json");
    assert_eq!((&refused["id"], &refused["kind"]), (&json!(0), &json!("refused")));
}
