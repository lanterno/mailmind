//! The directory against a fake Stalwart on loopback that answers JMAP as Stalwart 1.2.3 does (the shapes
//! tests/stalwart/test_directory.py pins against the real one): `x:Account/query` paged with its total, and
//! `x:Account/get` of the page's ids in the same request. The issuer's public name is `mail.example.test`, never
//! reached: the directory asks the fake through `via`.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_stalwart::directory::{Directory, DirectoryError, Listing, PAGE, sub_of};
use mm_stalwart::oidc::Issuer;
use serde_json::{Value, json};

const ISSUER: &str = "https://mail.example.test";
const KEY: &str = "API_fictional-read-only-key";

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(format!("reach {host}"))) }
    }
    fn run(&self, _: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug)]
struct Closed;

impl Outside for Closed {
    fn open(&self, _: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        Err(Tripped(format!("reach {host}")))
    }
    fn run(&self, _: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// How the fake answers.
#[derive(Clone)]
enum Mode {
    /// As Stalwart does.
    Faithful,
    /// The total grows by one after the first page, as when a person is made during the walk.
    MovingTotal,
    /// The query's state changes after the first page, its total unchanged, as when one person is made and another
    /// deleted during the walk.
    MovingState,
    /// Every page after the first comes back empty, its total unchanged.
    ShortPages,
    /// This status and body, whatever was asked.
    Answer(u16, String),
}

struct State {
    accounts: Vec<Value>,
    mode: Mode,
    /// Each request: its path, its authorization, and its JSON body.
    seen: Vec<(String, String, Value)>,
}

/// The fake Stalwart: answers every request at /jmap/ from `accounts`, in the order given.
struct Fake {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl Fake {
    fn start(accounts: Vec<Value>, mode: Mode) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State { accounts, mode, seen: Vec::new() }));
        let serving = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve(stream, &serving);
            }
        });
        Fake { port, state }
    }

    fn directory(&self) -> Directory {
        let issuer = Issuer::new(ISSUER, &format!("http://127.0.0.1:{}", self.port)).unwrap();
        Directory::new(&issuer, Secret::new(KEY.to_owned()), Arc::new(Open)).unwrap()
    }

    fn list(&self) -> Result<Listing, DirectoryError> {
        self.directory().list()
    }

    fn seen(&self) -> Vec<(String, String, Value)> {
        self.state.lock().unwrap().seen.clone()
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut chunk).unwrap();
        if n == 0 {
            return;
        }
        buffer.extend_from_slice(&chunk[..n]);
        let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
        let length = head
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
            .unwrap_or(0usize);
        if buffer.len() >= end + 4 + length {
            break (head, buffer[end + 4..end + 4 + length].to_vec());
        }
    };
    let path = head.lines().next().unwrap().split(' ').nth(1).unwrap().to_owned();
    let authorization = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim()))
        .unwrap_or("")
        .to_owned();
    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (status, answer) = {
        let mut state = state.lock().unwrap();
        state.seen.push((path.clone(), authorization, request.clone()));
        let asked = state.seen.len();
        answer(&state, &path, &request, asked)
    };
    let reply = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
    stream.write_all(reply.as_bytes()).unwrap();
}

/// What Stalwart would answer the `asked`th request.
fn answer(state: &State, path: &str, request: &Value, asked: usize) -> (u16, String) {
    if let Mode::Answer(status, body) = &state.mode {
        return (*status, body.clone());
    }
    if path != "/jmap/" {
        return (404, "{}".into());
    }
    let query = &request["methodCalls"][0][1];
    let position = query["position"].as_u64().unwrap() as usize;
    let limit = query["limit"].as_u64().unwrap() as usize;
    let mut total = state.accounts.len();
    let query_state = if matches!(state.mode, Mode::MovingState) && asked > 1 { "o" } else { "n" };
    let mut page: Vec<&Value> = state.accounts.iter().skip(position).take(limit).collect();
    match state.mode {
        Mode::MovingTotal if asked > 1 => total += 1,
        Mode::ShortPages if asked > 1 => page.clear(),
        _ => {}
    }
    let ids: Vec<&Value> = page.iter().map(|a| &a["id"]).collect();
    let body = json!({
        "methodResponses": [
            ["x:Account/query", {"accountId": "b", "queryState": query_state, "canCalculateChanges": true,
                                 "position": position, "ids": ids, "total": total}, "q"],
            ["x:Account/get", {"accountId": "b", "state": "n", "list": page, "notFound": []}, "g"],
        ],
        "sessionState": "ff4ad8f8",
    });
    (200, body.to_string())
}

/// The three accounts a fresh install lists, as list-accounts.resp.json recorded them from Stalwart 1.2.3, with the
/// permissions the directory also asks for.
fn recorded() -> Vec<Value> {
    vec![
        json!({"@type": "User", "id": "b", "emailAddress": "admin@example.test", "roles": {"@type": "Admin"},
               "permissions": {"@type": "Inherit"}, "quotas": {}, "usedDiskQuota": 0}),
        json!({"@type": "User", "id": "c", "emailAddress": "ada@example.test", "roles": {"@type": "User"},
               "permissions": {"@type": "Inherit"}, "quotas": {"maxDiskQuota": 104857600}, "usedDiskQuota": 2048}),
        json!({"@type": "User", "id": "d", "emailAddress": "bob@example.test", "roles": {"@type": "User"},
               "permissions": {"@type": "Inherit"}, "quotas": {}, "usedDiskQuota": 0}),
    ]
}

/// `n` people, the ids Stalwart would give them from 1.
fn many(n: u64) -> Vec<Value> {
    (1..=n)
        .map(|number| {
            json!({"@type": "User", "id": id_of(number), "emailAddress": format!("person{number}@example.test"),
                   "roles": {"@type": "User"}, "permissions": {"@type": "Inherit"}, "quotas": {}, "usedDiskQuota": 0})
        })
        .collect()
}

/// Stalwart's id for a number: base 32 in its alphabet, the most significant letter first.
fn id_of(mut number: u64) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz792013";
    let mut letters = Vec::new();
    loop {
        letters.push(ALPHABET[(number % 32) as usize]);
        number /= 32;
        if number == 0 {
            break;
        }
    }
    letters.reverse();
    String::from_utf8(letters).unwrap()
}

fn person(id: &str, roles: Value, permissions: Value) -> Value {
    json!({"@type": "User", "id": id, "emailAddress": format!("{id}@example.test"), "roles": roles,
           "permissions": permissions, "quotas": {}, "usedDiskQuota": 0})
}

// ── a listing ─────────────────────────────────────────────────────────────────

#[test]
fn a_fresh_install_lists_its_three_people_with_the_admin_by_role() {
    let fake = Fake::start(recorded(), Mode::Faithful);
    let listing = fake.list().unwrap();
    assert!(listing.complete);
    let found: Vec<_> = listing
        .people
        .iter()
        .map(|p| (p.sub.as_str(), p.email.as_str(), p.admin, p.disabled, p.used, p.quota))
        .collect();
    assert_eq!(
        found,
        vec![
            ("1", "admin@example.test", true, false, 0, None),
            ("2", "ada@example.test", false, false, 2048, Some(104_857_600)),
            ("3", "bob@example.test", false, false, 0, None),
        ]
    );
}

#[test]
fn the_listing_asks_jmap_on_the_back_channel_with_the_key_and_reads_each_page_in_the_same_request() {
    let fake = Fake::start(recorded(), Mode::Faithful);
    assert_eq!(fake.directory().jmap_endpoint().host, "127.0.0.1");
    fake.list().unwrap();
    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    let (path, authorization, request) = &seen[0];
    assert_eq!(path, "/jmap/");
    assert_eq!(authorization, &format!("Bearer {KEY}"));
    assert_eq!(request["using"], json!(["urn:ietf:params:jmap:core", "urn:stalwart:jmap"]));
    let calls = request["methodCalls"].as_array().unwrap();
    assert_eq!(calls[0][0], "x:Account/query");
    assert_eq!(calls[0][1], json!({"position": 0, "limit": PAGE, "calculateTotal": true}));
    assert_eq!(calls[1][0], "x:Account/get");
    assert_eq!(calls[1][1]["#ids"], json!({"resultOf": "q", "name": "x:Account/query", "path": "/ids"}));
    let properties: Vec<&str> =
        calls[1][1]["properties"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    for wanted in ["emailAddress", "roles", "permissions", "usedDiskQuota", "quotas"] {
        assert!(properties.contains(&wanted), "{wanted}");
    }
}

#[test]
fn the_walk_pages_until_the_total_is_reached() {
    let fake = Fake::start(many(2 * PAGE + 7), Mode::Faithful);
    let listing = fake.list().unwrap();
    assert!(listing.complete);
    assert_eq!(listing.people.len() as u64, 2 * PAGE + 7);
    let positions: Vec<u64> =
        fake.seen().iter().map(|(_, _, r)| r["methodCalls"][0][1]["position"].as_u64().unwrap()).collect();
    assert_eq!(positions, vec![0, PAGE, 2 * PAGE]);
    let subs: Vec<String> = listing.people.iter().map(|p| p.sub.clone()).collect();
    let wanted: Vec<String> = (1..=2 * PAGE + 7).map(|n| n.to_string()).collect();
    assert_eq!(subs, wanted);
}

#[test]
fn a_page_exactly_at_the_total_asks_no_further() {
    let fake = Fake::start(many(PAGE), Mode::Faithful);
    assert!(fake.list().unwrap().complete);
    assert_eq!(fake.seen().len(), 1);
}

#[test]
fn an_install_with_no_one_is_a_complete_empty_listing() {
    let fake = Fake::start(Vec::new(), Mode::Faithful);
    assert_eq!(fake.list().unwrap(), Listing { people: Vec::new(), complete: true });
}

#[test]
fn a_total_that_moves_during_the_walk_makes_the_listing_incomplete() {
    let fake = Fake::start(many(PAGE + 3), Mode::MovingTotal);
    let listing = fake.list().unwrap();
    assert!(!listing.complete);
    assert_eq!(fake.seen().len(), 2);
}

#[test]
fn a_query_state_that_moves_during_the_walk_makes_the_listing_incomplete_though_the_total_holds() {
    let fake = Fake::start(many(PAGE + 3), Mode::MovingState);
    let listing = fake.list().unwrap();
    assert!(!listing.complete);
    assert_eq!(fake.seen().len(), 2);
    // And a walk whose state holds is complete.
    assert!(Fake::start(many(PAGE + 3), Mode::Faithful).list().unwrap().complete);
}

#[test]
fn a_short_page_before_the_total_makes_the_listing_incomplete() {
    let fake = Fake::start(many(PAGE + 3), Mode::ShortPages);
    let listing = fake.list().unwrap();
    assert!(!listing.complete);
    assert_eq!(listing.people.len() as u64, PAGE);
}

#[test]
fn an_id_listed_twice_makes_the_listing_incomplete() {
    let mut accounts = recorded();
    accounts.push(accounts[1].clone());
    let fake = Fake::start(accounts, Mode::Faithful);
    assert!(!fake.list().unwrap().complete);
}

#[test]
fn an_account_that_cant_be_read_makes_the_listing_incomplete() {
    for broken in [
        json!({"@type": "User", "id": "e", "roles": {"@type": "User"}, "permissions": {"@type": "Inherit"},
               "quotas": {}, "usedDiskQuota": 0}),
        person("e", json!({"@type": "User"}), json!({"@type": "SomethingNew"})),
        json!({"@type": "User", "id": "e", "emailAddress": "e@example.test", "permissions": {"@type": "Inherit"},
               "quotas": {}, "usedDiskQuota": 0}),
        json!({"@type": "User", "id": "e", "emailAddress": "e@example.test", "roles": {"@type": "User"},
               "permissions": {"@type": "Inherit"}, "quotas": {"maxDiskQuota": "lots"}, "usedDiskQuota": 0}),
    ] {
        let mut accounts = recorded();
        accounts.push(broken);
        let listing = Fake::start(accounts, Mode::Faithful).list().unwrap();
        assert!(!listing.complete);
        assert_eq!(listing.people.len(), 3);
    }
}

#[test]
fn a_group_is_not_a_person() {
    let mut accounts = recorded();
    accounts.push(json!({"@type": "Group", "id": "e", "emailAddress": "team@example.test"}));
    let listing = Fake::start(accounts, Mode::Faithful).list().unwrap();
    assert!(listing.complete);
    assert_eq!(listing.people.len(), 3);
}

// ── who is an admin, who is disabled ──────────────────────────────────────────

#[test]
fn only_the_built_in_admin_role_makes_an_admin() {
    let accounts = vec![
        person("b", json!({"@type": "Admin"}), json!({"@type": "Inherit"})),
        // Every account permission there is, granted one by one: still not the Admin role.
        person(
            "c",
            json!({"@type": "User"}),
            json!({"@type": "Merge", "enabledPermissions": {"sysAccountGet": true, "sysAccountQuery": true}}),
        ),
        person(
            "d",
            json!({"@type": "User"}),
            json!({"@type": "Replace", "enabledPermissions": {
            "authenticate": true, "sysAccountGet": true, "sysAccountUpdate": true, "sysAccountCreate": true}}),
        ),
        // A custom role, whatever it holds.
        person("e", json!({"@type": "Custom", "roleIds": {"b": true}}), json!({"@type": "Inherit"})),
        person("f", json!({"@type": "User"}), json!({"@type": "Inherit"})),
    ];
    let listing = Fake::start(accounts, Mode::Faithful).list().unwrap();
    assert!(listing.complete);
    let admins: Vec<bool> = listing.people.iter().map(|p| p.admin).collect();
    assert_eq!(admins, vec![true, false, false, false, false]);
}

#[test]
fn a_person_whose_authenticate_is_taken_away_is_disabled() {
    let accounts = vec![
        // As Stalwart's admin disables a person (support/stalwart.py's set_disabled).
        person("b", json!({"@type": "User"}), json!({"@type": "Merge", "disabledPermissions": {"authenticate": true}})),
        // Permissions that replace the inherited ones and don't give authenticate back.
        person("c", json!({"@type": "User"}), json!({"@type": "Replace", "enabledPermissions": {"emailSend": true}})),
        person(
            "d",
            json!({"@type": "User"}),
            json!({"@type": "Replace", "enabledPermissions": {"authenticate": true},
                                                    "disabledPermissions": {"authenticate": true}}),
        ),
        person(
            "e",
            json!({"@type": "User"}),
            json!({"@type": "Replace", "enabledPermissions": {"authenticate": true}}),
        ),
        person("f", json!({"@type": "User"}), json!({"@type": "Merge", "disabledPermissions": {"emailSend": true}})),
        person("g", json!({"@type": "User"}), json!({"@type": "Inherit"})),
    ];
    let listing = Fake::start(accounts, Mode::Faithful).list().unwrap();
    assert!(listing.complete);
    let disabled: Vec<bool> = listing.people.iter().map(|p| p.disabled).collect();
    assert_eq!(disabled, vec![true, true, true, false, false, false]);
}

// ── errors ────────────────────────────────────────────────────────────────────

#[test]
fn a_refused_key_and_an_unreachable_server_are_different_errors() {
    let refused = Fake::start(recorded(), Mode::Answer(401, r#"{"status":401}"#.into())).list();
    assert_eq!(refused, Err(DirectoryError::Refused("key_refused")));
    let forbidden = Fake::start(recorded(), Mode::Answer(403, r#"{"status":403}"#.into())).list();
    assert_eq!(forbidden, Err(DirectoryError::Refused("key_refused")));
    let down = Fake::start(recorded(), Mode::Answer(503, "{}".into())).list();
    assert_eq!(down, Err(DirectoryError::Unreachable("ServerError")));
    let nonsense = Fake::start(recorded(), Mode::Answer(200, "not json".into())).list();
    assert_eq!(nonsense, Err(DirectoryError::Refused("jmap_answer")));
}

#[test]
fn a_method_error_is_the_listings_error() {
    let error = |kind: &str| {
        json!({"methodResponses": [["error", {"type": kind}, "q"], ["error", {"type": kind}, "g"]]}).to_string()
    };
    let forbidden = Fake::start(recorded(), Mode::Answer(200, error("forbidden"))).list();
    assert_eq!(forbidden, Err(DirectoryError::Refused("key_refused")));
    let unavailable = Fake::start(recorded(), Mode::Answer(200, error("serverUnavailable"))).list();
    assert_eq!(unavailable, Err(DirectoryError::Unreachable("ServerError")));
}

#[test]
fn a_query_without_its_total_is_refused() {
    let body = json!({"methodResponses": [
        ["x:Account/query", {"ids": ["b"], "position": 0}, "q"],
        ["x:Account/get", {"list": [recorded()[0].clone()], "notFound": []}, "g"],
    ]});
    let listing = Fake::start(Vec::new(), Mode::Answer(200, body.to_string())).list();
    assert_eq!(listing, Err(DirectoryError::Refused("query_total")));
}

#[test]
fn no_server_listening_is_unreachable() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let issuer = Issuer::new(ISSUER, &format!("http://127.0.0.1:{port}")).unwrap();
    let directory = Directory::new(&issuer, Secret::new(KEY.to_owned()), Arc::new(Open)).unwrap();
    assert!(matches!(directory.list(), Err(DirectoryError::Unreachable(_))));
}

#[test]
fn a_host_outside_refuses_is_never_asked() {
    let fake = Fake::start(recorded(), Mode::Faithful);
    let issuer = Issuer::new(ISSUER, &format!("http://127.0.0.1:{}", fake.port)).unwrap();
    let directory = Directory::new(&issuer, Secret::new(KEY.to_owned()), Arc::new(Closed)).unwrap();
    assert_eq!(directory.list(), Err(DirectoryError::Unreachable("Refused")));
    assert!(fake.seen().is_empty());
}

#[test]
fn a_key_that_cant_go_in_a_header_is_refused_before_anything_is_sent() {
    let issuer = Issuer::new(ISSUER, "http://127.0.0.1:9").unwrap();
    for key in ["", "two words", "line\r\nbreak"] {
        let made = Directory::new(&issuer, Secret::new(key.to_owned()), Arc::new(Open));
        assert_eq!(made.err(), Some(DirectoryError::Refused("key_text")));
    }
}

// ── what prints, and the sub ──────────────────────────────────────────────────

#[test]
fn neither_the_key_nor_a_persons_address_prints() {
    let fake = Fake::start(recorded(), Mode::Faithful);
    let directory = fake.directory();
    assert!(!format!("{directory:?}").contains(KEY));
    let listing = directory.list().unwrap();
    let printed = format!("{listing:?}");
    assert!(!printed.contains("example.test"), "{printed}");
    let refused = DirectoryError::Refused("key_refused").to_string();
    assert!(!refused.contains(KEY));
}

#[test]
fn the_sub_is_the_account_id_read_as_a_number() {
    assert_eq!(sub_of("a").as_deref(), Some("0"));
    assert_eq!(sub_of("b").as_deref(), Some("1"));
    assert_eq!(sub_of("d").as_deref(), Some("3"));
    assert_eq!(sub_of("3").as_deref(), Some("31"));
    assert_eq!(sub_of("ba").as_deref(), Some("32"));
    assert_eq!(sub_of("bc").as_deref(), Some("34"));
    for number in [0, 1, 31, 32, 1023, 1024, 4_294_967_295] {
        assert_eq!(sub_of(&id_of(number)), Some(number.to_string()));
    }
    for not_an_id in ["", "B", "b-c", "8", "33333333333333"] {
        assert_eq!(sub_of(not_an_id), None, "{not_an_id}");
    }
}
