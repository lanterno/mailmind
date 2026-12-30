//! A webmail person's tokens (`InstallTokens`): one refresh however many ask at once, the rotated refresh token sealed
//! before the access token is handed out, a grant the provider ended signing the person out and closing their App,
//! a token the IMAP or SMTP server refused tried once more with a fresh one, a sign-in provisioning the person's
//! mailbox at the install's mail server, and the liveness check. The token endpoint is a fake, in process for the
//! tokens alone and on loopback behind the front, shaped as Stalwart 1.2.3 answers; the mailbox is an IMAP server and an
//! SMTP server on loopback that take OAUTHBEARER. Every address is at example.test.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, Response};
use mm_accounts::directory::InstallMail;
use mm_accounts::ports::AccessTokens;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_oauth::{OAuthError, Tokens};
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, Settings};
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::held_tokens::{NOT_KEPT, SIGN_IN_NEEDED, TokenGrant};
use mm_server::install_tokens::{InstallTokens, REFRESH_ITEM};
use mm_server::people::{People, PeopleParts};
use mm_server::perimeter::{Own, PublicName};
use mm_server::person_outside::Reach;
use mm_server::sessions::COOKIE;
use mm_server::{App, Seams};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use rustls::{ServerConnection, StreamOwned};
use serde_json::json;

const ADA: &str = "ada@example.test";
const ISSUER: &str = "https://mail.example.test";
const WEBMAIL: &str = "webmail.example.test";
const CLIENT: &str = "mailmind-webmail";
/// The test's now, in seconds since the epoch.
const NOW: i64 = 1_796_525_469;

/// A clock a test moves.
#[derive(Debug)]
struct TestClock(AtomicI64);

impl TestClock {
    fn new() -> Arc<TestClock> {
        Arc::new(TestClock(AtomicI64::new(NOW * 1_000_000)))
    }

    fn shift(&self, seconds: i64) {
        self.0.fetch_add(seconds * 1_000_000, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Moment {
        Moment::from_micros(self.0.load(Ordering::SeqCst))
    }
}

/// Sealed items in memory, whose keeping can be made to fail.
#[derive(Debug, Default)]
struct Sealed {
    items: Mutex<HashMap<String, String>>,
    failing: Mutex<bool>,
}

impl Sealed {
    fn item(&self, item: &str) -> Option<String> {
        self.items.lock().unwrap().get(item).cloned()
    }

    fn fail(&self, failing: bool) {
        *self.failing.lock().unwrap() = failing;
    }
}

impl Keychain for Sealed {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.item(item).map(Secret::new))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        if *self.failing.lock().unwrap() {
            return Err(KeychainProblem);
        }
        self.items.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.items.lock().unwrap().remove(item).is_some())
    }
}

/// The token endpoint, in process: each refresh rotates the refresh token (`refresh-1`, `refresh-2`, ...) and gives
/// an access token of the same number, an hour long, unless told to answer otherwise. Slow enough that callers
/// asking at once overlap.
#[derive(Debug, Default)]
struct Endpoint {
    refreshed: Mutex<Vec<String>>,
    answers: Mutex<VecDeque<OAuthError>>,
}

impl Endpoint {
    fn refreshes(&self) -> Vec<String> {
        self.refreshed.lock().unwrap().clone()
    }
}

impl TokenGrant for Endpoint {
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OAuthError> {
        std::thread::sleep(Duration::from_millis(50));
        let mut refreshed = self.refreshed.lock().unwrap();
        refreshed.push(refresh.expose().to_owned());
        if let Some(error) = self.answers.lock().unwrap().pop_front() {
            return Err(error);
        }
        let n = refreshed.len();
        Ok(Tokens {
            access: Secret::new(format!("access-{n}")),
            refresh: Some(Secret::new(format!("refresh-{n}"))),
            id_token: None,
            expires_in: Some(3600),
        })
    }
}

/// Ada's tokens, bound to the endpoint, her refresh token `refresh-0` sealed: how many times she was signed out.
struct Held {
    tokens: Arc<InstallTokens>,
    sealed: Arc<Sealed>,
    endpoint: Arc<Endpoint>,
    clock: Arc<TestClock>,
    signed_out: Arc<AtomicUsize>,
}

/// What a token asked for came to, when it was refused.
fn refusal(asked: Result<Secret, Fault>) -> Option<Fault> {
    asked.err()
}

fn held() -> Held {
    let (sealed, endpoint, clock) = (Arc::new(Sealed::default()), Arc::new(Endpoint::default()), TestClock::new());
    sealed.put(REFRESH_ITEM, &Secret::new("refresh-0".to_owned())).unwrap();
    let tokens = Arc::new(InstallTokens::new(sealed.clone(), clock.clone()));
    let signed_out = Arc::new(AtomicUsize::new(0));
    let counted = signed_out.clone();
    assert!(tokens.bind(
        endpoint.clone(),
        ADA,
        Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })
    ));
    Held { tokens, sealed, endpoint, clock, signed_out }
}

#[test]
fn callers_asking_at_once_make_one_refresh_and_share_its_token() {
    let held = held();
    let asking: Vec<_> = (0..8)
        .map(|_| {
            let tokens = held.tokens.clone();
            std::thread::spawn(move || tokens.access_token(ADA, None).unwrap().expose().to_owned())
        })
        .collect();
    let given: Vec<String> = asking.into_iter().map(|asked| asked.join().unwrap()).collect();
    assert!(given.iter().all(|token| token == "access-1"), "{given:?}");
    assert_eq!(held.endpoint.refreshes(), ["refresh-0"]);
}

#[test]
fn a_token_with_time_left_is_kept_and_one_near_its_end_is_refreshed_with_the_rotated_refresh_token() {
    let held = held();
    assert_eq!(held.tokens.access().unwrap().expose(), "access-1");
    held.clock.shift(3600 - 301);
    assert_eq!(held.tokens.access().unwrap().expose(), "access-1");
    assert_eq!(held.endpoint.refreshes().len(), 1);
    held.clock.shift(2);
    assert_eq!(held.tokens.access().unwrap().expose(), "access-2");
    assert_eq!(held.endpoint.refreshes(), ["refresh-0", "refresh-1"]);
}

#[test]
fn the_rotated_refresh_token_is_sealed_before_its_access_token_is_handed_out() {
    let held = held();
    assert_eq!(held.tokens.access().unwrap().expose(), "access-1");
    assert_eq!(held.sealed.item(REFRESH_ITEM).as_deref(), Some("refresh-1"));

    // It can't be sealed: no token is handed out, and the old one stays sealed.
    held.clock.shift(3600);
    held.sealed.fail(true);
    assert_eq!(refusal(held.tokens.access()), Some(NOT_KEPT));
    assert_eq!(held.sealed.item(REFRESH_ITEM).as_deref(), Some("refresh-1"));
    assert_eq!(refusal(held.tokens.access()), Some(NOT_KEPT));
    // Once it can, the rotated one is sealed and its token handed out, with no second refresh.
    held.sealed.fail(false);
    assert_eq!(held.tokens.access().unwrap().expose(), "access-2");
    assert_eq!(held.sealed.item(REFRESH_ITEM).as_deref(), Some("refresh-2"));
    assert_eq!(held.endpoint.refreshes(), ["refresh-0", "refresh-1"]);
}

#[test]
fn a_refused_token_is_refreshed_at_the_next_ask() {
    let held = held();
    assert_eq!(held.tokens.access_token(ADA, None).unwrap().expose(), "access-1");
    // Another address's refusal changes nothing.
    held.tokens.refused("bob@example.test");
    assert_eq!(held.tokens.access_token(ADA, None).unwrap().expose(), "access-1");
    held.tokens.refused(ADA);
    assert_eq!(held.tokens.access_token(ADA, None).unwrap().expose(), "access-2");
    assert!(held.tokens.access_token("bob@example.test", None).is_err());
}

#[test]
fn a_grant_the_provider_ended_needs_a_sign_in_deletes_the_sealed_token_and_signs_out_once() {
    let held = held();
    held.endpoint.answers.lock().unwrap().push_back(OAuthError::InvalidGrant);
    assert_eq!(refusal(held.tokens.access()), Some(SIGN_IN_NEEDED));
    assert_eq!(held.sealed.item(REFRESH_ITEM), None);
    assert_eq!(held.signed_out.load(Ordering::SeqCst), 1);
    // Nothing more is asked of the provider until the person signs in again.
    assert_eq!(refusal(held.tokens.access()), Some(SIGN_IN_NEEDED));
    assert_eq!(held.endpoint.refreshes().len(), 1);
    assert_eq!(held.signed_out.load(Ordering::SeqCst), 1);

    held.tokens
        .signed_in(Tokens {
            access: Secret::new("access-signed-in".to_owned()),
            refresh: Some(Secret::new("refresh-signed-in".to_owned())),
            id_token: None,
            expires_in: Some(3600),
        })
        .unwrap();
    assert_eq!(held.sealed.item(REFRESH_ITEM).as_deref(), Some("refresh-signed-in"));
    assert_eq!(held.tokens.access().unwrap().expose(), "access-signed-in");
}

#[test]
fn a_provider_that_doesnt_answer_signs_no_one_out() {
    let held = held();
    held.endpoint.answers.lock().unwrap().push_back(OAuthError::Unreachable("ConnectionRefused"));
    assert_eq!(held.tokens.access().unwrap_err().class, "SignInUnreachable");
    assert_eq!(held.signed_out.load(Ordering::SeqCst), 0);
    assert_eq!(held.tokens.access().unwrap().expose(), "access-2");
    assert_eq!(held.endpoint.refreshes(), ["refresh-0", "refresh-0"]);
}

#[test]
fn without_a_sealed_refresh_token_a_login_needs_a_sign_in_and_signs_no_one_out() {
    let held = held();
    held.sealed.delete(REFRESH_ITEM).unwrap();
    assert_eq!(refusal(held.tokens.access()), Some(SIGN_IN_NEEDED));
    assert!(held.endpoint.refreshes().is_empty());
    assert_eq!(held.signed_out.load(Ordering::SeqCst), 0);
}

// The mailbox: an IMAP server on loopback that takes OAUTHBEARER.

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(format!("reach {host}"))) }
    }

    fn run(&self, program: &str) -> Result<(), Tripped> {
        Err(Tripped(format!("run {program}")))
    }
}

/// An IMAP server on loopback, over TLS from the first byte, offering OAUTHBEARER with SASL-IR: each AUTHENTICATE
/// gets the next answer it was given, or `otherwise`; it keeps each initial response it was sent.
struct Imap {
    port: u16,
    sent: Arc<Mutex<Vec<String>>>,
    answers: Arc<Mutex<VecDeque<&'static str>>>,
}

impl Imap {
    fn start(otherwise: &'static str) -> Imap {
        let config = common::tls();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let imap = Imap { port, sent: Arc::default(), answers: Arc::default() };
        let (sent, answers) = (imap.sent.clone(), imap.answers.clone());
        std::thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { return };
                let tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), tcp);
                let (sent, answers) = (sent.clone(), answers.clone());
                std::thread::spawn(move || {
                    let _ = serve_imap(BufReader::new(tls), &sent, &answers, otherwise);
                });
            }
        });
        imap
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

fn serve_imap(
    mut stream: BufReader<StreamOwned<ServerConnection, TcpStream>>,
    sent: &Mutex<Vec<String>>,
    answers: &Mutex<VecDeque<&'static str>>,
    otherwise: &'static str,
) -> std::io::Result<()> {
    stream.get_mut().write_all(b"* OK [CAPABILITY IMAP4rev1 AUTH=OAUTHBEARER SASL-IR] ready\r\n")?;
    stream.get_mut().flush()?;
    let mut line = String::new();
    while stream.read_line(&mut line)? > 0 {
        let words: Vec<&str> = line.split_whitespace().collect();
        let tag = words.first().copied().unwrap_or("*");
        let command = words.get(1).map(|c| c.to_uppercase()).unwrap_or_default();
        let said = match command.as_str() {
            "AUTHENTICATE" => {
                sent.lock().unwrap().push(words.get(3).copied().unwrap_or_default().to_owned());
                let answer = answers.lock().unwrap().pop_front().unwrap_or(otherwise);
                format!("{tag} {answer}\r\n")
            }
            "LOGOUT" => format!("* BYE\r\n{tag} OK bye\r\n"),
            _ => format!("{tag} NO not here\r\n"),
        };
        stream.get_mut().write_all(said.as_bytes())?;
        stream.get_mut().flush()?;
        if command == "LOGOUT" {
            return Ok(());
        }
        line.clear();
    }
    Ok(())
}

const LET_IN: &str = "OK [CAPABILITY IMAP4rev1] logged in";
const REFUSED: &str = "NO [AUTHENTICATIONFAILED] invalid token";

/// A webmail person's App, Ada's mailbox provisioned on `imap`, her tokens bound to the in-process endpoint and given
/// at her sign-in.
struct Mailbox {
    app: App,
    endpoint: Arc<Endpoint>,
    _home: tempfile::TempDir,
}

fn mailbox(imap: &Imap) -> Mailbox {
    mailbox_sending(imap, 1)
}

/// Ada's mailbox, as `mailbox`, sending through the SMTP server at `smtp_port`.
fn mailbox_sending(imap: &Imap, smtp_port: u16) -> Mailbox {
    let home = tempfile::tempdir().unwrap();
    let clock = TestClock::new();
    let seams = Seams {
        clock: clock.clone(),
        outside: Arc::new(Open),
        keychain: Arc::new(Sealed::default()),
        sanitizer: Arc::new(mm_server::real::Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        sign_in: mm_server::account_tokens::SignInApps::default(),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let settings = Settings { home: home.path().to_path_buf() };
    let assembly = Assembly { own: Own::loopback(8721), mode: Mode::Person, limit: None, verdicts_by: None };
    let app = App::assemble_with(&Environment::from_pairs([]), &settings, home.path().join("dist"), &assembly, &seams)
        .map_err(|not| not.why)
        .unwrap();
    let endpoint = Arc::new(Endpoint::default());
    let tokens = app.tokens.clone().unwrap();
    assert!(tokens.bind(endpoint.clone(), ADA, Box::new(|| {})));
    tokens
        .signed_in(Tokens {
            access: Secret::new("access-0".to_owned()),
            refresh: Some(Secret::new("refresh-0".to_owned())),
            id_token: None,
            expires_in: Some(3600),
        })
        .unwrap();
    let mail = InstallMail { host: "127.0.0.1".to_owned(), imap_port: imap.port, smtp_port };
    app.directory.provision(ADA, &mail, &*app.account_events).unwrap();
    Mailbox { app, endpoint, _home: home }
}

impl Mailbox {
    /// A sync of Ada's INBOX: the class of what stopped it. Past the login, this server says NO.
    fn sync(&self) -> &'static str {
        self.app.ingest.sync_folder(ADA, "INBOX", false, None).map(|_| "").unwrap_or_else(|e| e.class())
    }
}

#[test]
fn a_token_the_imap_server_refused_is_tried_once_more_with_a_fresh_one() {
    let imap = Imap::start(LET_IN);
    let mailbox = mailbox(&imap);
    imap.answers.lock().unwrap().push_back(REFUSED);
    let stopped = mailbox.sync();
    assert_ne!(stopped, "LoginTokenRefused");
    let sent = imap.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_ne!(sent[0], sent[1], "the second login sent the same token");
    assert_eq!(mailbox.endpoint.refreshes(), ["refresh-0"]);
}

#[test]
fn a_token_refused_twice_is_the_logins_refusal_and_tried_no_more() {
    let imap = Imap::start(REFUSED);
    let mailbox = mailbox(&imap);
    assert_eq!(mailbox.sync(), "LoginTokenRefused");
    assert_eq!(imap.sent().len(), 2);
    assert_eq!(mailbox.endpoint.refreshes().len(), 1);
    // The login is held back: the next sync sends nothing and refreshes nothing, and still says to sign in again.
    assert_eq!(mailbox.sync(), "LoginTokenRefused");
    assert_eq!(imap.sent().len(), 2);
    assert_eq!(mailbox.endpoint.refreshes().len(), 1);
}

/// An SMTP server on loopback, over TLS from the first byte, offering OAUTHBEARER: each AUTH gets the next answer it
/// was given, or 235; it keeps each AUTH line it was sent and counts the messages it took.
struct Smtp {
    port: u16,
    auths: Arc<Mutex<Vec<String>>>,
    answers: Arc<Mutex<VecDeque<&'static str>>>,
    taken: Arc<AtomicUsize>,
}

impl Smtp {
    fn start() -> Smtp {
        let config = common::tls();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let smtp = Smtp { port, auths: Arc::default(), answers: Arc::default(), taken: Arc::default() };
        let (auths, answers, taken) = (smtp.auths.clone(), smtp.answers.clone(), smtp.taken.clone());
        std::thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { return };
                let tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), tcp);
                let (auths, answers, taken) = (auths.clone(), answers.clone(), taken.clone());
                std::thread::spawn(move || {
                    let _ = serve_smtp(BufReader::new(tls), &auths, &answers, &taken);
                });
            }
        });
        smtp
    }

    fn auths(&self) -> Vec<String> {
        self.auths.lock().unwrap().clone()
    }
}

fn serve_smtp(
    mut stream: BufReader<StreamOwned<ServerConnection, TcpStream>>,
    auths: &Mutex<Vec<String>>,
    answers: &Mutex<VecDeque<&'static str>>,
    taken: &AtomicUsize,
) -> std::io::Result<()> {
    stream.get_mut().write_all(b"220 ready\r\n")?;
    stream.get_mut().flush()?;
    let mut line = String::new();
    while stream.read_line(&mut line)? > 0 {
        let command = line.split_whitespace().next().unwrap_or("").to_uppercase();
        let said = match command.as_str() {
            "EHLO" => "250-fake\r\n250 AUTH OAUTHBEARER\r\n".to_owned(),
            "AUTH" => {
                auths.lock().unwrap().push(line.trim_end().to_owned());
                answers.lock().unwrap().pop_front().unwrap_or("235 ok").to_owned() + "\r\n"
            }
            "MAIL" | "RCPT" => "250 ok\r\n".to_owned(),
            "DATA" => {
                stream.get_mut().write_all(b"354 go on\r\n")?;
                stream.get_mut().flush()?;
                let mut body = String::new();
                while stream.read_line(&mut body)? > 0 && body != ".\r\n" {
                    body.clear();
                }
                taken.fetch_add(1, Ordering::SeqCst);
                "250 taken\r\n".to_owned()
            }
            "QUIT" => "221 bye\r\n".to_owned(),
            _ => "502 not here\r\n".to_owned(),
        };
        stream.get_mut().write_all(said.as_bytes())?;
        stream.get_mut().flush()?;
        if command == "QUIT" {
            return Ok(());
        }
        line.clear();
    }
    Ok(())
}

const SMTP_REFUSED: &str = "535 5.7.8 invalid token";

#[test]
fn a_send_whose_token_the_smtp_server_refused_goes_with_a_fresh_one() {
    let (imap, smtp) = (Imap::start(LET_IN), Smtp::start());
    let mailbox = mailbox_sending(&imap, smtp.port);
    smtp.answers.lock().unwrap().push_back(SMTP_REFUSED);
    let spec = mm_compose::spec::MessageSpec {
        account: ADA.to_owned(),
        account_name: "Ada".to_owned(),
        to: vec!["lin@example.test".to_owned()],
        subject: "Fabric".to_owned(),
        text: "Hi".to_owned(),
        ..mm_compose::spec::MessageSpec::default()
    };
    let compose = &mailbox.app.compose;
    let built = compose.outgoing.build(&spec).unwrap();
    let (id, _) = compose.outgoing.send(&built, "worker-1", "Fabric", None, ADA).unwrap();
    compose.delivery.send_one(id.unwrap()).unwrap();
    assert_eq!(smtp.taken.load(Ordering::SeqCst), 1, "the send didn't go");
    let auths = smtp.auths();
    assert_eq!(auths.len(), 2, "{auths:?}");
    assert_ne!(auths[0], auths[1], "the second login sent the same token");
    assert_eq!(mailbox.endpoint.refreshes(), ["refresh-0"]);
}

#[test]
fn an_accounts_test_whose_token_the_smtp_server_refused_tries_once_more_with_a_fresh_one() {
    let (imap, smtp) = (Imap::start(LET_IN), Smtp::start());
    let mailbox = mailbox_sending(&imap, smtp.port);
    smtp.answers.lock().unwrap().push_back(SMTP_REFUSED);
    let mut asked = serde_json::Map::new();
    asked.insert("email".to_owned(), json!(ADA));
    let tested = mailbox.app.connections.test(&asked).unwrap();
    assert_eq!(tested["connect"], json!(true), "{tested}");
    let auths = smtp.auths();
    assert_eq!(auths.len(), 2, "{auths:?}");
    assert_ne!(auths[0], auths[1], "the second login sent the same token");
    assert_eq!(mailbox.endpoint.refreshes(), ["refresh-0"]);
}

// Behind the front: a fake provider on loopback, as Stalwart 1.2.3 answers.

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

type Routes = Arc<Mutex<HashMap<String, (u16, String)>>>;

/// The fake provider: each path answers what its route says, 404 otherwise.
struct Provider {
    port: u16,
    routes: Routes,
    key: EcdsaKeyPair,
}

impl Provider {
    fn start() -> Provider {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes: Routes = Arc::default();
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let provider = Provider { port, routes: routes.clone(), key };
        let discovery = json!({
            "issuer": ISSUER,
            "authorization_endpoint": format!("{ISSUER}/login"),
            "token_endpoint": format!("{ISSUER}/auth/token"),
            "userinfo_endpoint": format!("{ISSUER}/auth/userinfo"),
            "jwks_uri": format!("{ISSUER}/auth/jwks.json"),
            "end_session_endpoint": format!("{ISSUER}/auth/logout"),
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
            "id_token_signing_alg_values_supported": ["ES256"],
            "code_challenge_methods_supported": ["S256"],
        });
        provider.route("/.well-known/openid-configuration", 200, &discovery.to_string());
        let point = provider.key.public_key().as_ref().to_vec();
        let jwk = json!({"kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": "default",
                         "x": base64url(&point[1..33]), "y": base64url(&point[33..65])});
        provider.route("/auth/jwks.json", 200, &json!({"keys": [jwk]}).to_string());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve_http(stream, &routes);
            }
        });
        provider
    }

    fn route(&self, path: &str, status: u16, body: &str) {
        self.routes.lock().unwrap().insert(path.to_owned(), (status, body.to_owned()));
    }

    /// The token endpoint answers a code with an ID token for Ada, answering `nonce`.
    fn answers(&self, nonce: &str) {
        let header = json!({"typ": "JWT", "alg": "ES256", "kid": "default"});
        let claims = json!({"iss": ISSUER, "sub": "2", "aud": CLIENT, "nbf": NOW, "iat": NOW, "exp": NOW + 900,
                            "nonce": nonce, "email": ADA, "email_verified": true});
        let input =
            format!("{}.{}", base64url(header.to_string().as_bytes()), base64url(claims.to_string().as_bytes()));
        let signature = self.key.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
        let id_token = format!("{input}.{}", base64url(signature.as_ref()));
        let answer = json!({"access_token": "access-for-tests", "token_type": "bearer", "expires_in": 3600,
                            "refresh_token": "refresh-for-tests", "id_token": id_token});
        self.route("/auth/token", 200, &answer.to_string());
    }
}

fn serve_http(mut stream: TcpStream, routes: &Routes) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let length: usize = head
        .split("\r\n")
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, value)| value.trim().parse().unwrap());
    let mut body = buffer[end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    let (status, body) = routes.lock().unwrap().get(&path).cloned().unwrap_or((404, "{}".to_owned()));
    let response = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

fn request(path: &str, cookies: &[(&str, &str)], headers: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path).header("host", WEBMAIL);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if !cookies.is_empty() {
        let cookie: Vec<String> = cookies.iter().map(|(n, v)| format!("{n}={v}")).collect();
        builder = builder.header("cookie", cookie.join("; "));
    }
    builder.body(Body::empty()).unwrap()
}

fn navigate(path: &str, cookies: &[(&str, &str)]) -> Request<Body> {
    request(
        path,
        cookies,
        &[("sec-fetch-site", "none"), ("sec-fetch-mode", "navigate"), ("sec-fetch-dest", "document")],
    )
}

fn set_cookies(response: &Response<Body>) -> HashMap<String, String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| {
            v.to_str().unwrap().split(';').next()?.split_once('=').map(|(n, v)| (n.to_owned(), v.to_owned()))
        })
        .collect()
}

fn query_of(url: &str) -> HashMap<String, String> {
    url.split_once('?')
        .map(|(_, query)| query)
        .unwrap_or_default()
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(n, v)| (n.to_owned(), decode(v)))
        .collect()
}

/// An install, its people and its front, on the fake provider.
struct Installed {
    _dir: tempfile::TempDir,
    provider: Provider,
    clock: Arc<TestClock>,
    front: Arc<Front>,
    runtime: tokio::runtime::Runtime,
}

impl Installed {
    fn new() -> Installed {
        Installed::with(Environment::from_pairs([]))
    }

    /// An install whose environment is `environment`.
    fn with(environment: Environment) -> Installed {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let key_file = dir.path().join("install-key");
        fs::write(&key_file, format!("{}\n", "5e".repeat(32))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&key_file, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let dist = dir.path().join("dist");
        fs::create_dir(&dist).unwrap();
        fs::write(dist.join("index.html"), "<meta name=\"csrf\" content=\"__CSRF_TOKEN__\">").unwrap();
        let clock = TestClock::new();
        let install: Arc<Sealed> = Arc::default();
        let seams = Seams {
            clock: clock.clone(),
            outside: Arc::new(Open),
            keychain: install.clone(),
            sanitizer: Arc::new(mm_server::real::Sanitizing),
            mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
            local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
            sign_in: mm_server::account_tokens::SignInApps::default(),
            gate_time: Arc::new(mm_server::gates::Monotonic),
        };
        let parts = PeopleParts {
            home,
            environment,
            install,
            key_file,
            dist,
            own: Own::with_public(8721, PublicName::parse(WEBMAIL).unwrap()),
            seams,
            workers: false,
            reach: Reach::system(Vec::new()),
        };
        let people = Arc::new(People::open(parts).unwrap());
        let provider = Provider::start();
        let front = Arc::new(
            Front::new(FrontParts {
                people,
                sign_in: SignIn {
                    issuer: ISSUER.to_owned(),
                    via: format!("http://127.0.0.1:{}", provider.port),
                    client: CLIENT.to_owned(),
                    secret: Secret::new("client-secret-for-tests".to_owned()),
                },
                cookie: COOKIE.to_owned(),
                clock: clock.clone(),
                outside: Arc::new(Open),
            })
            .unwrap(),
        );
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        Installed { _dir: dir, provider, clock, front, runtime }
    }

    fn ask(&self, request: Request<Body>) -> Response<Body> {
        let front = self.front.clone();
        self.runtime.block_on(async move { front.answer(request).await })
    }

    /// Ada signed in: her session's id.
    fn signed_in(&self) -> String {
        let login = self.ask(navigate("/auth/login", &[]));
        assert_eq!(login.status(), 302);
        let flow = set_cookies(&login);
        let query = query_of(login.headers()["location"].to_str().unwrap());
        self.provider.answers(&query["nonce"]);
        let cookies: Vec<(&str, &str)> =
            flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let callback =
            format!("/auth/callback?code=code-for-tests&state={}&iss=https%3A%2F%2Fmail.example.test", query["state"]);
        let callback = self.ask(navigate(&callback, &cookies));
        assert_eq!(callback.status(), 303, "{:?}", callback.headers());
        set_cookies(&callback).get(COOKIE).cloned().unwrap()
    }
}

#[test]
fn a_grant_ended_as_a_login_refreshes_signs_the_person_out_and_closes_their_app() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    let id = installed.front.people().id(ISSUER, "2");
    let person = installed.front.people().get(&id).unwrap();
    let tokens = person.app.tokens.clone().unwrap();
    assert_eq!(tokens.access_token(ADA, None).unwrap().expose(), "access-for-tests");
    drop(person);

    installed.provider.route("/auth/token", 400, "{\"error\":\"invalid_grant\"}");
    installed.clock.shift(3600);
    assert_eq!(refusal(tokens.access_token(ADA, None)), Some(SIGN_IN_NEEDED));
    assert!(installed.front.sessions().find(&ada).is_none(), "her session outlived her grant");
    let deadline = Instant::now() + Duration::from_secs(10);
    while installed.front.people().get(&id).is_some() {
        assert!(Instant::now() < deadline, "her App stayed open");
        std::thread::sleep(Duration::from_millis(20));
    }
    let after = installed.ask(request(
        "/api/folders",
        &[(COOKIE, &ada)],
        &[("sec-fetch-site", "same-origin"), ("sec-fetch-mode", "cors"), ("sec-fetch-dest", "empty")],
    ));
    assert_eq!(after.status(), 401);
}

#[test]
fn a_sign_in_provisions_the_persons_mailbox_at_the_installs_mail_server() {
    let installed = Installed::with(Environment::from_pairs([
        ("MAILMIND_SIGN_IN_ISSUER", ISSUER),
        ("MAILMIND_MAIL_HOST", "imap.example.test"),
        ("MAILMIND_MAIL_IMAP_PORT", "2993"),
        ("MAILMIND_MAIL_SMTP_PORT", "2465"),
    ]));
    installed.signed_in();
    let id = installed.front.people().id(ISSUER, "2");
    let person = installed.front.people().get(&id).unwrap();
    let account = person.app.directory.get(ADA).unwrap().expect("her mailbox wasn't provisioned");
    assert_eq!(account.imap_server(), Some(("imap.example.test".to_owned(), 2993)));
    let listed = person.app.directory.listed().unwrap();
    let entry = listed["accounts"].as_array().unwrap().iter().find(|a| a["email"] == ADA).unwrap();
    assert_eq!(entry["smtp_port"], json!(2465), "{entry}");
    assert_eq!(person.app.tokens.clone().unwrap().access_token(ADA, None).unwrap().expose(), "access-for-tests");
}

#[test]
fn the_liveness_check_counts_a_grant_its_refresh_found_ended_as_the_person_gone() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    installed.provider.route("/auth/userinfo", 200, &json!({"sub": "2", "email": ADA}).to_string());
    let check = || {
        let front = installed.front.clone();
        installed.runtime.block_on(async move { front.check_liveness().await })
    };
    // Her token is good and the provider knows her: nobody is signed out.
    assert_eq!(check(), 0);
    assert!(installed.front.sessions().find(&ada).is_some());

    // Her token needs a refresh, and the provider ended her grant: the check signs her out, though userinfo would
    // still have answered.
    installed.provider.route("/auth/token", 400, "{\"error\":\"invalid_grant\"}");
    installed.clock.shift(3600);
    assert_eq!(check(), 1);
    assert!(installed.front.sessions().find(&ada).is_none(), "her session outlived her grant");
}
