//! The Claude API's client against a stand-in on loopback: what a request carries, how replies and errors come back,
//! when a call is sent again, and that the key never goes in the clear off this machine.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_assistant::ports::{LanguageModel, ModelError, Prompt};
use mm_claude::{ClaudeApi, Endpoint};
use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_net::Lines;
use serde_json::{Value, json};

const KEY: &str = "sk-ant-test-fake-key";

/// Lets everything through, and remembers the hosts it was asked about.
#[derive(Debug, Default)]
struct Open {
    reached: Mutex<Vec<String>>,
}

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        self.reached.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(host.to_owned());
        Ok(())
    }
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// Refuses every host.
#[derive(Debug)]
struct Closed;

impl Outside for Closed {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        Err(Tripped(host.to_owned()))
    }
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// A request as the stand-in read it: its head, lower-cased names, and its JSON body.
#[derive(Clone, Debug)]
struct Heard {
    request_line: String,
    headers: Vec<(String, String)>,
    body: Value,
}

impl Heard {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// A stand-in that answers each connection with the next of `answers` (status, extra headers, body) and keeps what
/// it was sent.
/// What the stand-in answers one request with: a status, headers beside the content type, and a body.
type Answer = (u16, Vec<(&'static str, &'static str)>, String);

fn stand_in(answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<Heard>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let url = format!("http://127.0.0.1:{}", listener.local_addr().expect("its address").port());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let kept = heard.clone();
    std::thread::spawn(move || {
        for (status, extra, body) in answers {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut read = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, length) = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    return;
                }
                read.extend_from_slice(&chunk[..n]);
                if let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&read[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                        .unwrap_or(0);
                    break (end, length);
                }
            };
            while read.len() < head_end + 4 + length {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                read.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&read[..head_end]).into_owned();
            let mut lines = head.split("\r\n");
            let request_line = lines.next().unwrap_or_default().to_owned();
            let headers = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(n, v)| (n.trim().to_lowercase(), v.trim().to_owned()))
                .collect();
            let sent = serde_json::from_slice(&read[head_end + 4..]).unwrap_or(Value::Null);
            kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Heard {
                request_line,
                headers,
                body: sent,
            });
            let mut answer = format!("HTTP/1.0 {status} X\r\ncontent-type: application/json\r\n");
            for (name, value) in extra {
                answer.push_str(&format!("{name}: {value}\r\n"));
            }
            answer.push_str(&format!("content-length: {}\r\n\r\n{body}", body.len()));
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    (url, heard)
}

fn answer(text: &str) -> String {
    json!({"type": "message", "model": "claude-opus-5-5", "stop_reason": "end_turn",
           "content": [{"type": "text", "text": text}], "usage": {"input_tokens": 12, "output_tokens": 3}})
    .to_string()
}

fn error(kind: &str, message: &str) -> String {
    json!({"type": "error", "error": {"type": kind, "message": message}}).to_string()
}

fn prompt(model: &str, fallback: bool) -> Prompt {
    Prompt {
        text: "Say hello.".into(),
        model: model.into(),
        max_tokens: 16000,
        schema: Some(json!({"type": "object", "properties": {"text": {"type": "string"}}})),
        effort: Some("medium".into()),
        fallback,
        system: Some("Be brief."),
    }
}

fn api(url: &str, outside: Arc<dyn Outside>) -> ClaudeApi {
    ClaudeApi::new(Secret::new(KEY.into()), Some(url), outside).with_limits(Duration::from_secs(5), 2)
}

fn heard(log: &Arc<Mutex<Vec<Heard>>>) -> Vec<Heard> {
    log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[test]
fn a_request_carries_the_key_the_version_the_prompt_and_the_refusal_fallback() {
    let (url, log) = stand_in(vec![(200, vec![], answer("  Hello.  "))]);
    let outside = Arc::new(Open::default());
    let reply = api(&url, outside.clone()).complete(&prompt("claude-opus-5-5", true)).expect("a reply");
    assert_eq!(
        (reply.text.as_str(), reply.model.as_str(), reply.stop_reason.as_str()),
        ("Hello.", "claude-opus-5-5", "end_turn")
    );
    assert_eq!((reply.usage.input_tokens, reply.usage.output_tokens), (12, 3));
    let [req] = heard(&log).try_into().expect("one request");
    assert_eq!(req.request_line, "POST /v1/messages HTTP/1.1");
    assert_eq!(req.header("x-api-key"), Some(KEY));
    assert_eq!(req.header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(req.header("anthropic-beta"), Some("server-side-fallback-2026-07-01"));
    assert_eq!(req.body["fallbacks"], "default");
    assert_eq!(req.body["system"], "Be brief.");
    assert_eq!(req.body["messages"], json!([{"role": "user", "content": "Say hello."}]));
    assert_eq!(req.body["output_config"]["effort"], "medium");
    assert_eq!(req.body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(*outside.reached.lock().expect("hosts"), vec!["127.0.0.1".to_owned()]);
}

#[test]
fn a_model_without_the_fallback_asks_for_none() {
    let (url, log) = stand_in(vec![(200, vec![], answer("Hi."))]);
    api(&url, Arc::new(Open::default())).complete(&prompt("claude-haiku-5-5", false)).expect("a reply");
    let [req] = heard(&log).try_into().expect("one request");
    assert!(req.header("anthropic-beta").is_none() && req.body.get("fallbacks").is_none());
}

#[test]
fn a_rate_limit_is_sent_again_and_a_rejected_key_is_not() {
    let (url, log) = stand_in(vec![
        (429, vec![("retry-after-ms", "1")], error("rate_limit_error", "slow down")),
        (200, vec![], answer("Second time.")),
    ]);
    let reply = api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect("a reply");
    assert_eq!((reply.text.as_str(), heard(&log).len()), ("Second time.", 2));

    let (url, log) = stand_in(vec![(401, vec![], error("authentication_error", "invalid x-api-key"))]);
    let failed = api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect_err("refused");
    assert_eq!(
        (failed.status, failed.permanent(), failed.plain().as_str()),
        (Some(401), true, "the API key was rejected")
    );
    assert!(!format!("{failed:?}").contains("sk-ant"));
    assert_eq!(heard(&log).len(), 1);
}

#[test]
fn an_overload_that_stays_gives_up_after_two_retries() {
    let busy = || (529, vec![("retry-after-ms", "1")], error("overloaded_error", "busy"));
    let (url, log) = stand_in(vec![busy(), busy(), busy()]);
    let failed = api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect_err("busy");
    assert_eq!((failed.status, failed.permanent(), heard(&log).len()), (Some(529), false, 3));
    assert_eq!(failed.plain(), "the API answered 529");
}

/// Told to come back in a minute, it doesn't wait that out: what the API said is what became of the call.
#[test]
fn a_stop_ends_the_wait_before_a_call_is_sent_again() {
    let (url, log) = stand_in(vec![(429, vec![("retry-after", "60")], error("rate_limit_error", "slow down"))]);
    let lines = Arc::new(Lines::default());
    let client = api(&url, Arc::new(Open::default())).held_in(lines.clone());
    std::thread::scope(|scope| {
        let asked = scope.spawn(|| client.complete(&prompt("claude-opus-5-5", true)));
        while log.lock().expect("the log").is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        let cut = std::time::Instant::now();
        lines.cut();
        assert_eq!(asked.join().expect("no panic").expect_err("told to wait").status, Some(429));
        assert!(cut.elapsed() < Duration::from_secs(20), "{:?}", cut.elapsed());
    });
}

#[test]
fn an_account_with_no_credit_left_is_named_and_not_a_bad_request() {
    let words = "Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or \
                 purchase credits.";
    let (url, log) = stand_in(vec![(400, vec![], error("invalid_request_error", words))]);
    let failed =
        api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect_err("no credit");
    assert_eq!(
        (failed.status, failed.no_credit(), failed.permanent(), heard(&log).len()),
        (Some(400), Some("Anthropic"), true, 1)
    );
    assert_eq!(failed.plain(), "the Anthropic account has no credit left");
}

#[test]
fn a_bad_request_says_its_status() {
    let (url, _) = stand_in(vec![(400, vec![], error("invalid_request_error", "bad request"))]);
    let failed = api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect_err("bad");
    assert_eq!((failed.status, failed.permanent(), failed.plain().as_str()), (Some(400), true, "the API answered 400"));
}

#[test]
fn a_key_the_api_quotes_in_what_isnt_words_is_taken_out_as_json_writes_it() {
    use mm_claude::wire::said;
    let key = "sk-ant-test-\"quoted\"\\key";
    let body = json!({"type": "error", "error": {"message": {"got": key, "why": "bad"}}}).to_string();
    assert_eq!(said(body.as_bytes(), Some(key)), "{\"got\":\"<key>\",\"why\":\"bad\"}");
}

#[test]
fn the_key_is_taken_out_of_all_the_api_said_before_it_is_cut_short() {
    use mm_claude::wire::{SAID_MOST, said};
    // The key starts before the cut and runs past it.
    let lead = "x".repeat(SAID_MOST - 30);
    let quoted = error("invalid_request_error", &format!("{lead} bad X-Api-Key: {KEY} and more after it"));
    let kept = said(quoted.as_bytes(), Some(KEY));
    assert_eq!(kept.chars().count(), SAID_MOST);
    assert!(!kept.contains("sk-ant") && kept.ends_with("X-Api-Key: <key> and more"), "{kept}");
    assert_eq!(said(error("x", &format!("{KEY}, {KEY}")).as_bytes(), Some(KEY)), "<key>, <key>");
    assert_eq!(said(error("x", "no key here").as_bytes(), Some("")), "no key here");
    // A message that isn't words is said as compact JSON, in its own order and its own characters.
    let odd = json!({"type": "error", "error": {"message": {"z": 1, "a": "caf\u{e9}"}}}).to_string();
    assert_eq!(said(odd.as_bytes(), None), "{\"z\":1,\"a\":\"caf\u{e9}\"}");

    let (url, _) = stand_in(vec![(400, vec![], quoted)]);
    let failed = api(&url, Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true)).expect_err("bad");
    assert_eq!(failed, mm_assistant::ports::ModelError::new(format!("Claude API 400: {kept}"), Some(400)));
}

#[test]
fn a_refusal_reads_as_an_empty_reply_and_only_the_text_after_a_fallback_counts() {
    let refused = json!({"stop_reason": "refusal", "content": [], "model": "claude-opus-5-5"}).to_string();
    let handed = json!({"model": "claude-opus-5-5", "stop_reason": "end_turn", "content": [
        {"type": "text", "text": "half"}, {"type": "fallback", "to": {"model": "claude-opus-4-8"}},
        {"type": "text", "text": "whole"}]})
    .to_string();
    let (url, _) = stand_in(vec![(200, vec![], refused), (200, vec![], handed)]);
    let client = api(&url, Arc::new(Open::default()));
    let reply = client.complete(&prompt("claude-opus-5-5", true)).expect("a refusal");
    assert!(reply.refused() && reply.text.is_empty());
    let reply = client.complete(&prompt("claude-opus-5-5", true)).expect("a reply");
    assert_eq!((reply.text.as_str(), reply.model.as_str()), ("whole", "claude-opus-4-8"));
}

#[test]
fn the_key_goes_in_the_clear_only_to_this_machine() {
    let outside = Arc::new(Open::default());
    let failed = api("http://api.example.test", outside.clone())
        .complete(&prompt("claude-opus-5-5", true))
        .expect_err("plain HTTP off this machine");
    assert_eq!(failed.status, None);
    assert!(outside.reached.lock().expect("hosts").is_empty(), "nothing was reached");
}

#[test]
fn a_url_that_breaks_the_rules_a_base_url_is_held_to_reaches_nothing() {
    // ANTHROPIC_BASE_URL's, as the one a person chooses: https anywhere, plain http only to this machine, no user,
    // query or fragment, a port from 1 to 65535, nothing in brackets but an IPv6 address, at most 500 characters.
    let (url, log) = stand_in(vec![(200, vec![], answer("never"))]);
    let broken = [
        "http://api.example.test".to_owned(),
        url.replace("http://", "http://pat@"),
        format!("{url}/?beta=1"),
        format!("{url}/#top"),
        format!("{url}:"),
        format!(" {url}"),
        format!("{url}/{}", "v".repeat(500)),
        "http://localhost:0".to_owned(),
        "http://localhost:".to_owned(),
        "http://127.0.0.1:65536".to_owned(),
        "http://[v1.fe]:8080".to_owned(),
        "http://[fe80::1%25en0]:8080".to_owned(),
        "ftp://127.0.0.1".to_owned(),
        " ".to_owned(),
    ];
    for given in broken {
        let outside = Arc::new(Open::default());
        let failed = api(&given, outside.clone()).complete(&prompt("claude-opus-5-5", true)).expect_err("no address");
        assert_eq!(failed, ModelError::new("Claude API unreachable: no API address", None), "{given:?}");
        assert!(outside.reached.lock().expect("hosts").is_empty(), "{given:?}: nothing was reached");
    }
    assert!(heard(&log).is_empty(), "nothing was sent");
    // Within them, its trailing / dropped, it is asked; none, or an empty one, is the API's own, an address the
    // tripwire is asked about (and here refuses).
    let reply = api(&format!("{url}/"), Arc::new(Open::default())).complete(&prompt("claude-opus-5-5", true));
    assert_eq!(reply.expect("a reply").text, "never");
    for own in [None, Some("")] {
        let client =
            ClaudeApi::new(Secret::new(KEY.into()), own, Arc::new(Closed)).with_limits(Duration::from_secs(5), 0);
        let failed = client.complete(&prompt("claude-opus-5-5", true)).expect_err("refused");
        assert_eq!(failed, ModelError::new("Claude API unreachable: Connection error.", None), "{own:?}");
    }
}

#[test]
fn a_key_with_a_space_or_a_line_break_in_it_is_a_refused_key_and_never_sent() {
    // Nor any character outside ASCII: none can go in a header.
    let outside_ascii = ["sk-ant-t\u{e9}st", "sk-ant\u{200b}", "\u{feff}sk-ant", "sk-ant-\u{2026}"];
    for spaced in
        ["sk-ant-one\nsk-ant-two", "sk-ant one", "sk-ant\tone", "sk-ant\u{0}"].into_iter().chain(outside_ascii)
    {
        let (url, log) = stand_in(vec![(200, vec![], answer("never"))]);
        let outside = Arc::new(Open::default());
        let api = ClaudeApi::new(Secret::new(spaced.into()), Some(&url), outside.clone());
        let failed = api.complete(&prompt("claude-opus-5-5", true)).expect_err("refused");
        assert_eq!(
            (failed.status, failed.permanent(), failed.plain().as_str()),
            (Some(401), true, "the API key was rejected")
        );
        assert_eq!(
            failed,
            mm_assistant::ports::ModelError::new("Claude API 401: the key was refused", Some(401)),
            "{spaced:?}"
        );
        assert_eq!(api.list_models().expect_err("refused").status, Some(401), "{spaced:?}");
        assert!(heard(&log).is_empty() && outside.reached.lock().expect("hosts").is_empty(), "{spaced:?}");
        assert!(!format!("{failed:?}").contains("sk-ant"));
    }
}

/// A stand-in that answers each request with a head saying a long body, then a blank every fifth of a second for ten
/// seconds: never idle a second, never done in time.
fn trickling() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let url = format!("http://127.0.0.1:{}", listener.local_addr().expect("its address").port());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                let _ = stream.read(&mut chunk);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n");
                for _ in 0..50 {
                    std::thread::sleep(Duration::from_millis(200));
                    if stream.write_all(b" ").is_err() {
                        return;
                    }
                }
            });
        }
    });
    url
}

#[test]
fn an_attempt_is_held_to_its_time_limit_all_told_however_the_answer_trickles_in() {
    let client = ClaudeApi::new(Secret::new(KEY.into()), Some(&trickling()), Arc::new(Open::default()))
        .with_limits(Duration::from_secs(1), 0);
    let timed_out = ModelError::new("Claude API unreachable: Request timed out.", None);
    let began = std::time::Instant::now();
    assert_eq!(client.list_models().expect_err("timed out"), timed_out);
    assert!(began.elapsed() < Duration::from_millis(2500), "{:?}", began.elapsed());
    let began = std::time::Instant::now();
    assert_eq!(client.complete(&prompt("claude-opus-5-5", true)).expect_err("timed out"), timed_out);
    assert!(began.elapsed() < Duration::from_millis(2500), "{:?}", began.elapsed());
}

#[test]
fn a_host_the_tripwire_refuses_is_never_reached() {
    let (url, log) = stand_in(vec![(200, vec![], answer("never"))]);
    let failed = api(&url, Arc::new(Closed)).complete(&prompt("claude-opus-5-5", true)).expect_err("refused");
    assert_eq!((failed.status, failed.plain().as_str()), (None, "couldn't reach it"));
    assert!(heard(&log).is_empty());
}

#[test]
fn an_endpoint_is_read_from_its_url() {
    let parsed = Endpoint::parse("https://api.anthropic.com").expect("the API's own");
    assert_eq!(
        (parsed.tls, parsed.host.as_str(), parsed.port, parsed.base.as_str()),
        (true, "api.anthropic.com", 443, "")
    );
    let fake = Endpoint::parse("http://127.0.0.1:8123/proxy/").expect("a stand-in's");
    assert_eq!((fake.tls, fake.port, fake.base.as_str(), fake.loopback()), (false, 8123, "/proxy", true));
    assert!(Endpoint::parse("http://[::1]:9/").expect("IPv6").loopback());
    assert!(!Endpoint::parse("http://localhost.example.test").expect("a name").loopback());
    assert_eq!(Endpoint::parse("ftp://api.example.test"), None);
    // The scheme in any case.
    let upper = Endpoint::parse("HTTPS://api.example.test/v1").expect("a scheme in capitals");
    assert_eq!((upper.tls, upper.port, upper.base.as_str()), (true, 443, "/v1"));
    let mixed = Endpoint::parse("Http://127.0.0.1:11434/v1").expect("a scheme in mixed case");
    assert_eq!((mixed.tls, mixed.port, mixed.loopback()), (false, 11434, true));
    assert_eq!(Endpoint::parse("api.example.test/v1"), None);
}

#[test]
fn a_url_with_a_line_break_or_a_blank_inside_it_is_no_endpoint() {
    for url in [
        "https://api.example.test\r\nX-Api-Key: other",
        "https://api.example.test/v\n1",
        "http://127.0.0.1:8123/a b",
        "https://api.example.test\t/",
        "https://api.example.test\u{0}",
    ] {
        assert_eq!(Endpoint::parse(url), None, "{url:?}");
    }
    assert!(Endpoint::parse("  https://api.example.test/  ").is_some(), "blanks around it are trimmed");
}

#[test]
fn a_chunked_reply_is_read_whole() {
    let sent = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;ext=1\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
    let read = mm_claude::http::read_response(&mut &sent[..]).expect("a whole reply");
    assert_eq!((read.status, read.body.as_slice()), (200, &b"{\"a\":1}"[..]));
}

#[test]
fn a_chunked_reply_cut_short_is_a_lost_connection() {
    let sent = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n{\"a\"";
    assert_eq!(mm_claude::http::read_response(&mut &sent[..]), Err(mm_net::Lost("ConnectionLost")));
}

#[test]
fn a_chunk_larger_than_any_reply_is_refused_before_it_is_waited_for() {
    for size in ["ffffffffffffffff", "2000001"] {
        let sent = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{size}\r\nx");
        let read = mm_claude::http::read_response(&mut sent.as_bytes());
        assert_eq!(read, Err(mm_net::Lost("ResponseTooLarge")), "{size}");
    }
    let sent = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nx\r\n0\r\n\r\n";
    assert_eq!(mm_claude::http::read_response(&mut &sent[..]), Err(mm_net::Lost("ProtocolError")));
}

#[test]
fn the_models_a_key_may_ask_are_read_page_by_page_and_asked_once() {
    let first = json!({"data": [{"id": "claude-opus-5-5"}, {"id": "claude-sonnet-5-5"}], "has_more": true,
                       "first_id": "claude-opus-5-5", "last_id": "claude-sonnet-5-5"})
    .to_string();
    let second = json!({"data": [{"id": "claude-haiku-5-5"}, {"id": ""}, {"no": "id"}], "has_more": false,
                        "last_id": "claude-haiku-5-5"})
    .to_string();
    let (url, log) = stand_in(vec![(200, vec![], first), (200, vec![], second)]);
    let ids = api(&url, Arc::new(Open::default())).list_models().expect("a list");
    assert_eq!(ids, ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"]);
    let asked = heard(&log);
    let lines: Vec<&str> = asked.iter().map(|h| h.request_line.as_str()).collect();
    assert_eq!(
        lines,
        ["GET /v1/models?limit=1000 HTTP/1.1", "GET /v1/models?limit=1000&after_id=claude-sonnet-5-5 HTTP/1.1"]
    );
    assert_eq!((asked[0].header("x-api-key"), asked[0].header("anthropic-version")), (Some(KEY), Some("2026-10-21")));

    let (url, log) = stand_in(vec![(429, vec![("retry-after-ms", "1")], error("rate_limit_error", "slow down"))]);
    let failed = api(&url, Arc::new(Open::default())).list_models().expect_err("a person is waiting");
    assert_eq!((failed.status, heard(&log).len()), (Some(429), 1));
}

#[test]
fn a_refused_key_or_no_answer_is_no_list() {
    let (url, _) = stand_in(vec![(401, vec![], error("authentication_error", "invalid x-api-key"))]);
    let failed = api(&url, Arc::new(Open::default())).list_models().expect_err("refused");
    assert_eq!(failed.status, Some(401));
    assert!(!format!("{failed:?}").contains("sk-ant"));
    let unreached = api("http://127.0.0.1:9", Arc::new(Closed)).list_models().expect_err("nothing reached");
    assert_eq!((unreached.status, unreached.plain().as_str()), (None, "couldn't reach it"));
}
