//! The port a person opens for programs in the Mac app's process: shut until they turn it on, answering `/mcp` alone,
//! to a token the app gave, and shut again with the app. Every home is a temporary folder of fictional accounts.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use mm_host::{Home, Host};
use serde_json::{Value, json};

/// A key made for the tests: it guards only fictional mail.
const KEY: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";

/// A home with Ada's and Bea's accounts, which no server answers for, opened in the test world so nothing syncs.
fn opened(folder: &Path) -> Host {
    let accounts: Vec<Value> = [ADA, BEA]
        .iter()
        .map(|email| {
            json!({"email": email, "type": "imap", "host": "127.0.0.1", "port": 9, "starttls": false,
                   "credential": {"keychain": format!("account:{email}")}})
        })
        .collect();
    std::fs::write(folder.join("mailmind.config.json"), json!({"accounts": accounts}).to_string()).unwrap();
    let variables =
        [("MAILMIND_DB_KEY", KEY), ("MAILMIND_TEST_CLOCK", "paused"), ("MAILMIND_TEST_NOW", "2026-03-02T09:00:00Z")];
    Host::open(Home {
        folder: folder.to_path_buf(),
        variables: variables.map(|(name, value)| (name.to_owned(), value.to_owned())).to_vec(),
        stand_in: Some(folder.join("keychain.json")),
    })
    .unwrap()
}

fn asked(host: &Host, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let body = if method == "GET" { Vec::new() } else { body.to_string().into_bytes() };
    let answer = host.request(method, path, &body);
    (answer.status, serde_json::from_slice(&answer.body).unwrap())
}

fn post(host: &Host, path: &str, body: &Value) -> Value {
    let (status, answer) = asked(host, "POST", path, body);
    assert_eq!(status, 200, "{path}: {answer}");
    answer
}

/// What `path` refuses `body` with: its status and what a person is told.
fn refused(host: &Host, path: &str, body: &Value) -> (u16, String) {
    let (status, answer) = asked(host, "POST", path, body);
    (status, answer["detail"].as_str().unwrap_or_default().to_owned())
}

/// A port nothing listens on now.
fn free() -> u16 {
    TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

/// What `line` gets at `port`, sent as a program of this machine's would: None where nothing listens.
fn sent(port: u16, line: &str, token: &str, body: &Value) -> Option<(u16, Value)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let body = body.to_string();
    let head = format!(
        "{line} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         MCP-Protocol-Version: 2025-11-25\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    let _ = stream.write_all(body.as_bytes());
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    let text = String::from_utf8(got).unwrap();
    let (head, body) = text.split_once("\r\n\r\n")?;
    Some((head.split(' ').nth(1).unwrap().parse().unwrap(), serde_json::from_str(body).unwrap_or(Value::Null)))
}

/// The accounts a program with `token` is told of, or the status that refused it.
fn accounts(port: u16, token: &str) -> Result<Vec<String>, u16> {
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "list_accounts", "arguments": {}}});
    let (status, answer) = sent(port, "POST /mcp", token, &call).expect("a door");
    if status != 200 {
        return Err(status);
    }
    let told = answer["result"]["structuredContent"]["accounts"].as_array().unwrap_or_else(|| panic!("{answer}"));
    Ok(told.iter().map(|one| one["account"].as_str().unwrap_or_else(|| panic!("{one}")).to_owned()).collect())
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn no_port_is_open_until_a_person_says_so_and_then_only_programs_are_answered_there() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let (status, state) = asked(&host, "GET", "/api/programs", &Value::Null);
    assert_eq!(status, 200);
    assert_eq!(
        state,
        json!({"on": false, "open": false, "port": 8722, "url": "http://127.0.0.1:8722/mcp", "programs": []})
    );
    let added = post(&host, "/api/programs/add", &json!({"name": "watcher", "accounts": ["ADA@example.test"]}));
    let token = added["token"].as_str().unwrap();
    assert_eq!(token.len(), 43);
    assert_eq!(added["name"], "watcher");
    let one = &added["programs"]["programs"][0];
    assert_eq!((&one["name"], &one["accounts"], &one["trash"]), (&json!("watcher"), &json!([ADA]), &json!(false)));
    assert_eq!((&one["created"], &one["last_asked"]), (&json!("2026-03-02T09:00:00+00:00"), &Value::Null));
    let port = free();
    // The port is kept whether or not it is on.
    let state = post(&host, "/api/programs/door", &json!({"port": port}));
    assert_eq!((&state["on"], &state["open"], &state["port"]), (&json!(false), &json!(false), &json!(port)));
    assert!(sent(port, "POST /mcp", token, &json!({})).is_none());

    let state = post(&host, "/api/programs/door", &json!({"on": true}));
    assert_eq!((&state["on"], &state["open"]), (&json!(true), &json!(true)));
    assert_eq!(state["url"], format!("http://127.0.0.1:{port}/mcp"));
    assert!(!state.to_string().contains(token), "the token is told once");
    assert_eq!(accounts(port, token), Ok(vec![ADA.to_owned()]));
    assert_eq!(accounts(port, "another"), Err(401));
    let (_, state) = asked(&host, "GET", "/api/programs", &Value::Null);
    assert_eq!(state["programs"][0]["last_asked"], "2026-03-02T09:00:00+00:00");
    // The app's own routes aren't there, nor its page, with the token or without.
    for line in ["GET /", "GET /api/programs", "POST /api/programs/add", "GET /healthz", "GET /mcp/"] {
        let (status, _) = sent(port, line, token, &json!({})).unwrap();
        assert_eq!(status, 404, "{line}");
    }
    // Nor is the window's way in a program's: there `/mcp` is no route.
    assert_eq!(host.request("POST", "/mcp", b"{}").status, 404);

    post(&host, "/api/programs/revoke", &json!({"name": "watcher"}));
    assert_eq!(accounts(port, token), Err(401));
    assert_eq!(refused(&host, "/api/programs/revoke", &json!({"name": "watcher"})).0, 404);
}

/// What a program with `token` is answered by `tool`: its object, or the words it refused in.
fn called(port: u16, token: &str, tool: &str, arguments: &Value) -> Result<Value, String> {
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": tool, "arguments": arguments}});
    let answer = sent(port, "POST /mcp", token, &call).expect("a door").1["result"].clone();
    match answer["isError"] {
        Value::Bool(true) => Err(answer["content"][0]["text"].as_str().unwrap().to_owned()),
        _ => Ok(answer["structuredContent"].clone()),
    }
}

#[test]
fn a_person_lets_a_program_write_drafts_sees_each_and_undoes_it() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let added = post(&host, "/api/programs/add", &json!({"name": "watcher", "accounts": [ADA]}));
    assert_eq!(added["programs"]["programs"][0]["drafts"], json!(false));
    let token = added["token"].as_str().unwrap();
    let port = free();
    post(&host, "/api/programs/door", &json!({"on": true, "port": port}));
    let letter = json!({"account": ADA, "to": ["lin@example.test"], "subject": "Plans", "text": "Monday?"});
    assert!(called(port, token, "write_draft", &letter).unwrap_err().contains("the person can let you"));
    assert_eq!(asked(&host, "GET", "/api/programs/changes", &Value::Null), (200, json!({"changes": []})));

    let state = post(&host, "/api/programs/allow", &json!({"name": "watcher", "drafts": true}));
    assert_eq!(state["programs"][0]["drafts"], json!(true));
    let written = called(port, token, "write_draft", &letter).unwrap();
    // No server answers here, so it is kept until one does.
    assert_eq!((&written["account"], &written["on_server"]), (&json!(ADA), &json!(false)));
    let (_, shown) = asked(&host, "GET", "/api/programs/changes", &Value::Null);
    let id = shown["changes"][0]["id"].clone();
    assert_eq!(
        shown,
        json!({"changes": [{"id": id, "program": "watcher", "account": ADA, "at": "2026-03-02T09:00:00+00:00",
                            "kind": "draft", "subject": "Plans", "messages": null, "read": null, "starred": null,
                            "folder": null,
                            "standing": "kept", "undoable": true}]})
    );

    let left = post(&host, "/api/programs/changes/undo", &json!({"id": id}));
    let one = &left["changes"][0];
    assert_eq!((&one["standing"], &one["subject"], &one["undoable"]), (&json!("gone"), &Value::Null, &json!(false)));
    let (status, said) = refused(&host, "/api/programs/changes/undo", &json!({"id": id}));
    assert_eq!((status, said.as_str()), (404, "That draft is no longer there."));
    assert!(called(port, token, "delete_draft", &json!({"draft": written["draft"]})).is_err());

    post(&host, "/api/programs/allow", &json!({"name": "watcher", "drafts": false}));
    assert!(called(port, token, "write_draft", &letter).unwrap_err().contains("the person can let you"));
    let (status, said) = refused(&host, "/api/programs/allow", &json!({"name": "nobody", "drafts": true}));
    assert_eq!((status, said.as_str()), (404, "There is no program of that name."));
    for (path, body) in [
        ("/api/programs/allow", json!({"name": "watcher"})),
        ("/api/programs/allow", json!({"name": "watcher", "drafts": "yes"})),
        ("/api/programs/allow", json!({"name": "watcher", "drafts": true, "marks": "yes"})),
        ("/api/programs/changes/undo", json!({})),
        ("/api/programs/changes/undo", json!({"id": "one"})),
    ] {
        assert_eq!(refused(&host, path, &body).0, 400, "{path} {body}");
    }
    // Let in again as it is let write, both at once.
    let added = post(&host, "/api/programs/add", &json!({"name": "notes", "accounts": [BEA], "drafts": true}));
    let notes = &added["programs"]["programs"][1];
    assert_eq!((&notes["drafts"], &notes["marks"], &notes["moves"]), (&json!(true), &json!(false), &json!(false)));
}

/// The database of `folder`'s home, with two messages of Ada's: Plans and Tickets, numbered 1 and 2.
fn two_messages(folder: &Path) -> mm_store::Database {
    let database = mm_store::Database::new(
        folder.join("mailmind.db"),
        mm_store::DbKey::from_hex(KEY).unwrap(),
        std::sync::Arc::new(mm_host::stand_in::LoopbackOnly),
    );
    let mail = "INSERT INTO message_identity (key, account, identity) VALUES
                  (1, 'ada@example.test', '<1@x>'), (2, 'ada@example.test', '<2@x>');
                INSERT INTO messages (account, kind, folder, uid, message_id, thread_id, subject, ts, seen, message_key)
                  VALUES ('ada@example.test', 'imap', 'INBOX', 1, '<1@x>', 'a', 'Plans', 1, 0, 1),
                         ('ada@example.test', 'imap', 'INBOX', 2, '<2@x>', 'b', 'Tickets', 2, 0, 2);";
    database.write(|c| c.execute_batch(mail)).unwrap();
    database
}

#[test]
fn a_person_lets_a_program_mark_messages_sees_what_it_marked_and_undoes_it() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let database = two_messages(folder.path());
    let added = post(&host, "/api/programs/add", &json!({"name": "watcher", "accounts": [ADA]}));
    let (token, port) = (added["token"].as_str().unwrap(), free());
    post(&host, "/api/programs/door", &json!({"on": true, "port": port}));
    let both = json!({"messages": [1, 2], "read": true});
    assert!(called(port, token, "mark_messages", &both).unwrap_err().contains("the person can let you"));

    // Each permission is given apart: what isn't named stays.
    post(&host, "/api/programs/allow", &json!({"name": "watcher", "drafts": true}));
    let state = post(&host, "/api/programs/allow", &json!({"name": "watcher", "marks": true}));
    assert_eq!((&state["programs"][0]["drafts"], &state["programs"][0]["marks"]), (&json!(true), &json!(true)));
    assert_eq!(called(port, token, "mark_messages", &both).unwrap()["marked"], json!([1, 2]));
    called(port, token, "mark_messages", &json!({"messages": [2], "starred": true})).unwrap();
    let (_, shown) = asked(&host, "GET", "/api/programs/changes", &Value::Null);
    let (one, two) = (&shown["changes"][0], &shown["changes"][1]);
    let at = "2026-03-02T09:00:00+00:00";
    assert_eq!(
        one,
        &json!({"id": one["id"], "program": "watcher", "account": ADA, "at": at, "kind": "marks", "subject": "Tickets",
                "messages": 1, "read": null, "starred": true, "folder": null, "standing": "kept", "undoable": true})
    );
    assert_eq!(
        two,
        &json!({"id": two["id"], "program": "watcher", "account": ADA, "at": at, "kind": "marks", "subject": null,
                "messages": 2, "read": true, "starred": null, "folder": null, "standing": "kept", "undoable": true})
    );

    let left = post(&host, "/api/programs/changes/undo", &json!({"id": two["id"]}));
    assert_eq!((&left["changes"][0]["standing"], &left["changes"][1]["standing"]), (&json!("kept"), &json!("changed")));
    let flags = || -> Vec<(i64, i64)> {
        database
            .read(|c| {
                let mut rows = c.prepare("SELECT seen, flagged FROM messages ORDER BY uid")?;
                rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
            })
            .unwrap()
    };
    assert_eq!(flags(), [(0, 0), (0, 1)]);
    let (status, said) = refused(&host, "/api/programs/changes/undo", &json!({"id": two["id"]}));
    assert_eq!(
        (status, said.as_str()),
        (409, "There is nothing left to undo: the messages have been marked again since.")
    );

    post(&host, "/api/programs/allow", &json!({"name": "watcher", "marks": false}));
    assert!(called(port, token, "mark_messages", &both).is_err());
    let added = post(&host, "/api/programs/add", &json!({"name": "notes", "accounts": [BEA], "marks": true}));
    assert_eq!(added["programs"]["programs"][1]["marks"], json!(true));
}

#[test]
fn a_person_lets_a_program_archive_messages_sees_what_it_archived_and_undoes_it() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let database = two_messages(folder.path());
    let added = post(&host, "/api/programs/add", &json!({"name": "watcher", "accounts": [ADA], "marks": true}));
    let (token, port) = (added["token"].as_str().unwrap(), free());
    post(&host, "/api/programs/door", &json!({"on": true, "port": port}));
    let both = json!({"messages": [1, 2]});
    assert!(called(port, token, "archive_messages", &both).unwrap_err().contains("the person can let you"));
    let state = post(&host, "/api/programs/allow", &json!({"name": "watcher", "moves": true}));
    assert_eq!((&state["programs"][0]["marks"], &state["programs"][0]["moves"]), (&json!(true), &json!(true)));

    // No server answers for the account, so what is archived waits; which folders it has can't be said.
    assert_eq!(called(port, token, "archive_messages", &both).unwrap()["moved"], json!([1, 2]));
    assert!(called(port, token, "list_folders", &json!({"account": ADA})).unwrap_err().contains("reached"));
    let leaving = || -> i64 {
        let count = "SELECT COUNT(*) FROM messages WHERE pending_removal IS NOT NULL";
        database.read(|c| c.query_row(count, [], |r| r.get(0))).unwrap()
    };
    assert_eq!(leaving(), 2);
    let (_, shown) = asked(&host, "GET", "/api/programs/changes", &Value::Null);
    let one = &shown["changes"][0];
    assert_eq!(
        one,
        &json!({"id": one["id"], "program": "watcher", "account": ADA, "at": "2026-03-02T09:00:00+00:00",
                "kind": "moves", "subject": null, "messages": 2, "read": null, "starred": null, "folder": null,
                "standing": "kept", "undoable": true})
    );
    let left = post(&host, "/api/programs/changes/undo", &json!({"id": one["id"]}));
    assert_eq!((&left["changes"][0]["standing"], leaving()), (&json!("changed"), 0));
    assert_eq!(refused(&host, "/api/programs/changes/undo", &json!({"id": one["id"]})).0, 409);
}

#[test]
fn turned_off_it_answers_no_more_and_not_to_a_connection_it_had() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let port = free();
    post(&host, "/api/programs/door", &json!({"on": true, "port": port}));
    let mut kept = TcpStream::connect(("127.0.0.1", port)).unwrap();
    kept.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let ask = format!("GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    kept.write_all(ask.as_bytes()).unwrap();
    let mut got = [0u8; 12];
    kept.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"HTTP/1.1 405");

    let state = post(&host, "/api/programs/door", &json!({"on": false}));
    assert_eq!((&state["on"], &state["open"]), (&json!(false), &json!(false)));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "the port is let go of by the time it answers");
    let mut rest = Vec::new();
    let _ = kept.read_to_end(&mut rest);
    assert!(kept.write_all(ask.as_bytes()).and_then(|()| kept.read_exact(&mut got)).is_err());
    // On again at once, at the port it just let go of, and off with the app.
    post(&host, "/api/programs/door", &json!({"on": true}));
    assert!(sent(port, "GET /mcp", "", &json!({})).is_some());
    host.close();
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    // As it was left when the home opens again.
    let host = opened(folder.path());
    assert_eq!(asked(&host, "GET", "/api/programs", &Value::Null).1["open"], json!(true));
    assert!(sent(port, "GET /mcp", "", &json!({})).is_some());
}

#[test]
fn a_port_another_program_has_is_refused_and_what_was_open_stays() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let port = free();
    post(&host, "/api/programs/door", &json!({"on": true, "port": port}));
    let theirs = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let taken = theirs.local_addr().unwrap().port();
    let (status, said) = refused(&host, "/api/programs/door", &json!({"port": taken}));
    assert_eq!((status, said), (409, format!("Another program is using port {taken}. Choose another port.")));
    let state = asked(&host, "GET", "/api/programs", &Value::Null).1;
    assert_eq!((&state["open"], &state["port"]), (&json!(true), &json!(port)));
    assert!(sent(port, "GET /mcp", "", &json!({})).is_some());
    // Nor is it waited for where the person turns the door on and chooses it at once.
    post(&host, "/api/programs/door", &json!({"on": false}));
    assert_eq!(refused(&host, "/api/programs/door", &json!({"on": true, "port": taken})).0, 409);
    let state = asked(&host, "GET", "/api/programs", &Value::Null).1;
    assert_eq!((&state["on"], &state["port"]), (&json!(false), &json!(port)));
    post(&host, "/api/programs/door", &json!({"on": true}));
    let (status, said) = refused(&host, "/api/programs/door", &json!({"port": 80}));
    assert_eq!((status, said.as_str()), (400, "A port is a number from 1024 to 65535."));
    for body in [json!({"on": "yes"}), json!({"port": "one"})] {
        assert_eq!(refused(&host, "/api/programs/door", &body).0, 400, "{body}");
    }
    host.close();

    // Taken as the app starts, it is opened once the other program lets go of it.
    let theirs = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let host = opened(folder.path());
    let open = || asked(&host, "GET", "/api/programs", &Value::Null).1["open"] == json!(true);
    assert!(!open());
    drop(theirs);
    eventually("the door opens once its port is free", open);
    assert!(sent(port, "GET /mcp", "", &json!({})).is_some());
}

#[test]
fn turned_on_while_another_program_has_its_port_it_answers_once_that_one_lets_go() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let theirs = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = theirs.local_addr().unwrap().port();
    post(&host, "/api/programs/door", &json!({"port": port}));
    for _ in 0..2 {
        let state = post(&host, "/api/programs/door", &json!({"on": true}));
        assert_eq!((&state["on"], &state["open"], &state["port"]), (&json!(true), &json!(false), &json!(port)));
    }
    // Off again, it tries no more.
    post(&host, "/api/programs/door", &json!({"on": false}));
    drop(theirs);
    std::thread::sleep(Duration::from_secs(6));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

    let theirs = TcpListener::bind(("127.0.0.1", port)).unwrap();
    post(&host, "/api/programs/door", &json!({"on": true}));
    drop(theirs);
    let open = || asked(&host, "GET", "/api/programs", &Value::Null).1["open"] == json!(true);
    eventually("the door opens once its port is free", open);
    assert!(sent(port, "GET /mcp", "", &json!({})).is_some());
}

#[test]
fn a_program_is_let_in_only_under_a_name_of_its_own_to_accounts_that_are_here() {
    let folder = tempfile::tempdir().unwrap();
    let host = opened(folder.path());
    let new = |name: &str, accounts: Value| json!({"name": name, "accounts": accounts, "trash": true});
    let added = post(&host, "/api/programs/add", &new("notes", json!([ADA, BEA, "Bea@Example.Test"])));
    let one = &added["programs"]["programs"][0];
    assert_eq!((&one["accounts"], &one["trash"]), (&json!([ADA, BEA]), &json!(true)));
    for (body, words) in [
        (
            new("notes", json!([ADA])),
            "There is a program of that name already. Choose another name, or remove that one first.",
        ),
        (new("My Notes", json!([ADA])), "A program’s name is lowercase letters, digits and hyphens, at most 40."),
        (new("other", json!([])), "Name each account it may read."),
        (new("other", json!(["cyd@example.test"])), "cyd@example.test isn’t an account MailMind reads."),
        (new("other", json!([1])), "bad request"),
        (json!({"accounts": [ADA]}), "bad request"),
    ] {
        assert_eq!(refused(&host, "/api/programs/add", &body), (400, words.to_owned()), "{body}");
    }
    assert_eq!(asked(&host, "GET", "/api/programs", &Value::Null).1["programs"].as_array().unwrap().len(), 1);
}
