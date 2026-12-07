//! A shelf life over a socket: `POST /api/rules` gives a sender or a domain one, changes it and clears it, and
//! `GET /api/rules/expiry` says what the next round would take under one. What each refuses before anything is saved
//! or any server asked, and that a read-only process keeps the rule as it keeps any other. tests/api holds the preview
//! against a mail server, and core/crates/mm-curation/tests/expiry.rs the use cases on fakes.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::environment::{Environment, Settings};
use mm_server::{App, Seams, Server};
use serde_json::{Value, json};

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug)]
struct Empty;

impl Keychain for Empty {
    fn find(&self, _item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(None)
    }
}

struct Running {
    port: u16,
    csrf: String,
    _home: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
}

/// The server over a data directory with no accounts and a new database, run with `profile`.
fn running(profile: &str) -> Running {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("mailmind.config.json"), r#"{"accounts": []}"#).unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    // The database as a first start makes it.
    let made = (home.path().join("mailmind.db"), mm_store::DbKey::from_bytes([0x5e; 32]));
    mm_store::Database::new(made.0, made.1, Arc::new(Open)).ready(&Frozen).unwrap();
    let server = runtime.block_on(Server::bind(0)).unwrap();
    let port = server.port().unwrap();
    let key = "5e".repeat(32);
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", key.as_str()), ("MAILMIND_PROFILE", profile)]);
    let settings = Settings { home: home.path().to_path_buf() };
    let seams = Seams {
        clock: Arc::new(Frozen),
        outside: Arc::new(Open),
        keychain: Arc::new(Empty),
        sanitizer: Arc::new(mm_server::real::Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let dist = home.path().join("dist");
    let app = Arc::new(App::assemble(&environment, &settings, dist, port, &seams).unwrap());
    let csrf = app.csrf.clone();
    let (stop, stopped) = tokio::sync::watch::channel(false);
    runtime.spawn(server.run(app, stopped, Duration::from_secs(1)));
    std::mem::forget(stop);
    Running { port, csrf, _home: home, _runtime: runtime }
}

impl Running {
    /// A request that gets past every check: its status and its body.
    fn ask(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        let own = format!("127.0.0.1:{}", self.port);
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let sent = format!(
            "{method} {path} HTTP/1.1\r\nHost: {own}\r\nOrigin: http://{own}\r\nSec-Fetch-Site: same-origin\r\n\
             X-CSRF-Token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.csrf,
            body.len()
        );
        stream.write_all(sent.as_bytes()).unwrap();
        let mut got = Vec::new();
        let _ = stream.read_to_end(&mut got);
        let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(got[..end].to_vec()).unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_slice(&got[end + 4..]).unwrap())
    }

    fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.ask("POST", path, &body.to_string())
    }

    fn get(&self, path: &str) -> (u16, Value) {
        self.ask("GET", path, "")
    }

    /// The shelf lives the rule book lists.
    fn shelf_lives(&self) -> Value {
        self.get("/api/rules").1["rules"]["expire_hours"].clone()
    }
}

const LOOM: &str = "news@loom.example.test";

fn refused(detail: &str) -> Value {
    json!({"type": "/problems/refused", "title": "Refused", "status": 400, "detail": detail})
}

const NOT_A_SENDER: &str = "A rule names one address, such as name@example.com, or one domain, such as example.com.";
const NOT_HOURS: &str = "A shelf life is a whole number of hours, 1 or more.";

#[test]
fn a_shelf_life_is_set_listed_changed_and_cleared() {
    let server = running("full");
    let (status, set) =
        server.post("/api/rules", &json!({"token": " News@Loom.example.test ", "verdict": "expire", "hours": 48}));
    assert_eq!(status, 200);
    assert_eq!(
        set,
        json!({"ok": true, "token": LOOM, "placed_in": "expire_hours", "reclassified": 0, "trashed": false,
               "rules": {"keep_senders": [], "block_senders": [], "keep_domains": [], "block_domains": [],
                         "expire_hours": {LOOM: 48}, "filters": []}})
    );
    assert_eq!(server.shelf_lives(), json!({LOOM: 48}));
    server.post("/api/rules", &json!({"token": "loom.example.test", "verdict": "expire", "hours": "720"}));
    server.post("/api/rules", &json!({"token": LOOM, "verdict": "expire", "hours": 24}));
    assert_eq!(server.shelf_lives(), json!({"loom.example.test": 720, LOOM: 24}));
    let (status, cleared) = server.post("/api/rules", &json!({"token": LOOM, "verdict": "expire", "hours": 0}));
    assert_eq!((status, &cleared["placed_in"]), (200, &json!(null)));
    assert_eq!(server.shelf_lives(), json!({"loom.example.test": 720}));
}

#[test]
fn a_shelf_life_and_a_keep_or_a_block_leave_each_other_alone() {
    let server = running("full");
    server.post("/api/rules", &json!({"token": LOOM, "verdict": "keep"}));
    server.post("/api/rules", &json!({"token": LOOM, "verdict": "expire", "hours": 48}));
    let (_, removed) = server.post("/api/rules", &json!({"token": LOOM, "verdict": "remove"}));
    assert_eq!(
        (&removed["rules"]["keep_senders"], &removed["rules"]["expire_hours"]),
        (&json!([]), &json!({LOOM: 48}))
    );
    server.post("/api/rules", &json!({"token": LOOM, "verdict": "block"}));
    let (_, cleared) = server.post("/api/rules", &json!({"token": LOOM, "verdict": "expire", "hours": 0}));
    assert_eq!((&cleared["rules"]["block_senders"], &cleared["rules"]["expire_hours"]), (&json!([LOOM]), &json!({})));
}

#[test]
fn what_is_no_shelf_life_is_refused_in_words_and_nothing_is_saved() {
    let server = running("full");
    for (body, said) in [
        (json!({"verdict": "expire", "hours": 48}), NOT_A_SENDER),
        (json!({"token": "loom", "verdict": "expire", "hours": 48}), NOT_A_SENDER),
        (json!({"token": "7 news@loom.example.test", "verdict": "expire", "hours": 48}), NOT_A_SENDER),
        (json!({"token": LOOM, "verdict": "expire"}), NOT_HOURS),
        (json!({"token": LOOM, "verdict": "expire", "hours": -1}), NOT_HOURS),
    ] {
        assert_eq!(server.post("/api/rules", &body), (400, refused(said)), "{body}");
    }
    // What isn't a number at all is the schema's refusal, as any field's is.
    for hours in [json!("soon"), json!([48]), json!(1e300)] {
        let body = json!({"token": LOOM, "verdict": "expire", "hours": hours});
        assert_eq!(server.post("/api/rules", &body), (400, refused("bad request")), "{body}");
    }
    assert_eq!(server.shelf_lives(), json!({}));
}

#[test]
fn a_preview_with_no_account_to_read_takes_nothing_and_saves_nothing() {
    let server = running("full");
    assert_eq!(
        server.get("/api/rules/expiry?token=News%40Loom.example.test&hours=48"),
        (200, json!({"token": LOOM, "hours": 48, "count": 0, "examples": [], "results": []}))
    );
    assert_eq!(server.shelf_lives(), json!({}));
}

#[test]
fn a_preview_of_no_sender_or_no_hours_is_refused_in_words() {
    let server = running("full");
    for (asked, said) in [
        ("", NOT_A_SENDER),
        ("?hours=48", NOT_A_SENDER),
        ("?token=loom&hours=48", NOT_A_SENDER),
        ("?token=news%40loom.example.test", NOT_HOURS),
        ("?token=news%40loom.example.test&hours=0", NOT_HOURS),
        ("?token=news%40loom.example.test&hours=-3", NOT_HOURS),
        ("?token=news%40loom.example.test&hours=soon", "bad request"),
    ] {
        assert_eq!(server.get(&format!("/api/rules/expiry{asked}")), (400, refused(said)), "{asked}");
    }
}

#[test]
fn a_read_only_process_keeps_a_shelf_life_as_it_keeps_any_rule() {
    let server = running("read-only");
    let (status, set) = server.post("/api/rules", &json!({"token": LOOM, "verdict": "expire", "hours": 48}));
    assert_eq!((status, &set["rules"]["expire_hours"]), (200, &json!({LOOM: 48})));
    assert_eq!(server.get("/api/rules/expiry?token=loom.example.test&hours=24").0, 200);
}
