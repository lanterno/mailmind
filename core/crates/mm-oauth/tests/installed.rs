//! An installed app's sign-in in the browser: the page it asks for, the answer that comes back to a port on this machine
//! and whatever else reaches it, and the tokens a code or a refresh token gives, at a stand-in provider on loopback.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_oauth::OAuthError;
use mm_oauth::installed::{App, Asking, MICROSOFT, NoCode};

/// Lets this machine be reached and says which hosts were asked for.
#[derive(Debug, Default)]
struct Loopback(Mutex<Vec<String>>);

impl Outside for Loopback {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        self.0.lock().unwrap().push(host.to_owned());
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(host.to_owned())) }
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Err(Tripped("a program".to_owned()))
    }
}

/// A token endpoint that answers each request with the next of `answers`: its URL, and what it was sent.
fn provider(answers: Vec<(u16, &'static str)>) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (said, heard) = channel();
    std::thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut read = Vec::new();
            let mut chunk = [0; 4096];
            let whole = |read: &[u8]| {
                let text = String::from_utf8_lossy(read).into_owned();
                let (head, sent) = text.split_once("\r\n\r\n")?;
                let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse().ok());
                (sent.len() >= length.unwrap_or(0)).then(|| sent.to_owned())
            };
            let sent = loop {
                let n = stream.read(&mut chunk).unwrap();
                read.extend_from_slice(&chunk[..n]);
                if let Some(sent) = whole(&read) {
                    break sent;
                }
            };
            said.send(sent).unwrap();
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all((head + body).as_bytes()).unwrap();
        }
    });
    (url, heard)
}

fn app(url: &str) -> App {
    App::at(
        "an-app",
        &format!("{url}/authorize"),
        &format!("{url}/token"),
        MICROSOFT.scopes,
        Arc::<Loopback>::default(),
    )
    .unwrap()
}

/// `name`'s value in a form or a query, as it is written there.
fn value(of: &str, name: &str) -> Option<String> {
    let of = of.split_once('?').map_or(of, |(_, query)| query);
    of.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')).map(str::to_owned)
}

fn port(url: &str) -> u16 {
    value(url, "redirect_uri").unwrap().strip_prefix("http%3A%2F%2Flocalhost%3A").unwrap().parse().unwrap()
}

/// What the port answers a browser's request for `target`.
fn browses(port: u16, request: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(format!("{request}\r\nHost: localhost:{port}\r\n\r\n").as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

const SOON: Duration = Duration::from_secs(20);

/// The code `requests` come to, each made of the state the browser was sent with, and what each was answered.
fn comes_back(requests: &[&str]) -> (Result<String, NoCode>, Vec<String>) {
    let asking = Asking::begin().unwrap();
    let url = app("http://127.0.0.1:9").authorize_url(&asking, "ada@example.test");
    let state = value(&url, "state").unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| asking.code(Instant::now() + SOON, || false));
        let answers = requests.iter().map(|request| browses(port(&url), &request.replace("STATE", &state))).collect();
        (waiting.join().unwrap().map(|code| code.expose().to_owned()), answers)
    })
}

#[test]
fn the_browser_is_sent_with_no_secret_and_with_what_ties_its_answer_to_this_sign_in() {
    let (one, two) = (Asking::begin().unwrap(), Asking::begin().unwrap());
    let app = App::new("an-app", MICROSOFT, Arc::<Loopback>::default()).unwrap();
    let url = app.authorize_url(&one, "ada+news@example.test");
    assert!(url.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?response_type=code&"));
    for (name, wanted) in [
        ("client_id", "an-app"),
        ("login_hint", "ada%2Bnews%40example.test"),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ] {
        assert_eq!(value(&url, name).as_deref(), Some(wanted), "{name}");
    }
    let scope = value(&url, "scope").unwrap();
    assert!(scope.contains("IMAP.AccessAsUser.All") && scope.contains("SMTP.Send") && scope.contains("offline_access"));
    assert!(value(&url, "client_secret").is_none());
    let other = app.authorize_url(&two, "ada@example.test");
    for name in ["state", "code_challenge", "redirect_uri"] {
        assert_ne!(value(&url, name), value(&other, name), "{name}");
    }
}

#[test]
fn a_code_comes_back_whatever_else_reaches_the_port_first() {
    let (code, answers) = comes_back(&[
        "GET /favicon.ico HTTP/1.1",
        "GET /?code=forged&state=another HTTP/1.1",
        "GET /?code=forged HTTP/1.1",
        "GET /elsewhere?code=forged&state=STATE HTTP/1.1",
        "POST /?code=forged&state=STATE HTTP/1.1",
        "GET /?code=0.AX%2Bone%3D&state=STATE&session_state=x HTTP/1.1",
    ]);
    assert_eq!(code.as_deref(), Ok("0.AX+one="));
    let (last, others) = answers.split_last().unwrap();
    assert!(others.iter().all(|answer| answer.starts_with("HTTP/1.1 404")), "{others:?}");
    assert!(last.starts_with("HTTP/1.1 200") && last.contains("You’re signed in."), "{last}");
    // The page that held the code tells no other page of it, is kept nowhere, and runs nothing.
    for header in ["Referrer-Policy: no-referrer", "Cache-Control: no-store", "default-src 'none'"] {
        assert!(last.contains(header), "{header}");
    }
    assert!(!last.contains("0.AX"));
}

#[test]
fn a_person_who_says_no_is_told_from_a_provider_that_does() {
    for (said, why) in [("access_denied", NoCode::Declined), ("server_error", NoCode::Refused)] {
        let (code, answers) = comes_back(&[&format!("GET /?error={said}&state=STATE HTTP/1.1")]);
        assert_eq!(code, Err(why));
        assert!(answers[0].contains("You weren’t signed in."), "{}", answers[0]);
    }
}

#[test]
fn a_wait_ends_with_its_time_or_as_it_is_given_up() {
    let asking = Asking::begin().unwrap();
    assert_eq!(asking.code(Instant::now(), || false).map(drop), Err(NoCode::TimedOut));
    assert_eq!(asking.code(Instant::now() + SOON, || true).map(drop), Err(NoCode::Over));
}

/// A browser opens connections ahead of what it asks for, and may ask nothing on them.
#[test]
fn a_browsers_spare_connection_is_waited_past() {
    let asking = Asking::begin().unwrap();
    let url = app("http://127.0.0.1:9").authorize_url(&asking, "ada@example.test");
    let _spare = TcpStream::connect(("127.0.0.1", port(&url))).unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| asking.code(Instant::now() + SOON, || false));
        let began = Instant::now();
        browses(port(&url), &format!("GET /?code=one&state={} HTTP/1.1", value(&url, "state").unwrap()));
        assert_eq!(waiting.join().unwrap().unwrap().expose(), "one");
        assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    });
}

#[test]
fn a_code_and_a_refresh_token_give_tokens_with_no_secret_sent() {
    let answer = r#"{"token_type":"Bearer","expires_in":3599,"access_token":"access","refresh_token":"next"}"#;
    let (url, heard) = provider(vec![(200, answer), (200, answer)]);
    let (app, asking) = (app(&url), Asking::begin().unwrap());
    let tokens = app.exchange(&asking, &Secret::new("0.AX+one=".to_owned())).unwrap();
    assert_eq!((tokens.access.expose(), tokens.expires_in), ("access", Some(3599)));
    assert_eq!(tokens.refresh.unwrap().expose(), "next");
    let sent = heard.recv().unwrap();
    assert_eq!(value(&sent, "code").as_deref(), Some("0.AX%2Bone%3D"));
    assert_eq!(value(&sent, "client_id").as_deref(), Some("an-app"));
    assert_eq!(value(&sent, "redirect_uri"), value(&app.authorize_url(&asking, ""), "redirect_uri"));
    assert!(value(&sent, "code_verifier").is_some() && value(&sent, "client_secret").is_none());

    app.refresh(&Secret::new("next".to_owned())).unwrap();
    assert_eq!(heard.recv().unwrap(), "grant_type=refresh_token&refresh_token=next&client_id=an-app");
}

#[test]
fn a_refusal_says_whether_signing_in_again_helps() {
    let answers = vec![
        (400, r#"{"error":"invalid_grant"}"#),
        (400, r#"{"error":"interaction_required"}"#),
        (401, r#"{"error":"invalid_client"}"#),
        (503, "busy"),
        (400, r#"{"error":"invalid_scope"}"#),
    ];
    let (url, _heard) = provider(answers);
    let refused = |_| app(&url).refresh(&Secret::new("one".to_owned())).unwrap_err();
    assert_eq!(
        [(); 5].map(refused),
        [
            OAuthError::InvalidGrant,
            OAuthError::InvalidGrant,
            OAuthError::InvalidClient,
            OAuthError::Unreachable("ServerError"),
            OAuthError::Refused("token_status"),
        ]
    );
}

/// A code or a token goes in the clear to this machine alone, and to no host the app may not reach.
#[test]
fn nothing_goes_to_a_provider_in_the_clear_or_past_the_tripwire() {
    let outside = || Arc::<Loopback>::default() as Arc<dyn Outside>;
    assert!(
        App::at("an-app", "https://sign-in.example.test/a", "http://sign-in.example.test/t", "", outside()).is_none()
    );
    assert!(
        App::at("an-app", "http://sign-in.example.test/a", "https://sign-in.example.test/t", "", outside()).is_none()
    );
    assert!(App::new(" ", MICROSOFT, outside()).is_none() && App::new("an app", MICROSOFT, outside()).is_none());
    let guarded = Arc::new(Loopback::default());
    let app = App::new("an-app", MICROSOFT, guarded.clone()).unwrap();
    assert_eq!(app.refresh(&Secret::new("one".to_owned())).unwrap_err(), OAuthError::Unreachable("Refused"));
    assert_eq!(*guarded.0.lock().unwrap(), ["login.microsoftonline.com"]);
}
