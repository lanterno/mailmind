//! The webmail's front against a fake provider on loopback, shaped as Stalwart 1.2.3 answers, its ID tokens signed
//! with a P-256 key the test makes: the sign-in's redirect and cookies, its return checked, the session it begins
//! (rotated, carried by a `__Host-` cookie, ended by a POST that carries its CSRF token), what a request without one
//! is answered, a burst of failed returns turned away, and the liveness check ending the sessions and streams of
//! someone the provider no longer lets in. The issuer's public name is `mail.example.test`, never reached; the
//! webmail's is `webmail.example.test`. Requests are answered in process, with no socket.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, Response};
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::Seams;
use mm_server::environment::Environment;
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::people::{People, PeopleParts};
use mm_server::perimeter::{self, Own, PublicName};
use mm_server::person_outside::Reach;
use mm_server::sessions::COOKIE;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};

const ISSUER: &str = "https://mail.example.test";
const WEBMAIL: &str = "webmail.example.test";
const CLIENT: &str = "mailmind-webmail";
const ADA: &str = "ada@example.test";
/// The test's now, in seconds since the epoch.
const NOW: i64 = 1_796_525_469;

/// A clock a test moves.
#[derive(Debug)]
struct TestClock(AtomicI64);

impl Clock for TestClock {
    fn now(&self) -> Moment {
        Moment::from_micros(self.0.load(Ordering::SeqCst))
    }
}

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

/// An install's sealed items, in memory.
#[derive(Debug, Default)]
struct Install(Mutex<HashMap<String, String>>);

impl Keychain for Install {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.0.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.0.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.0.lock().unwrap().remove(item).is_some())
    }
}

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

/// The fake provider: each path answers what its route says, 404 otherwise; every path asked is kept.
struct Fake {
    port: u16,
    routes: Routes,
    asked: Arc<Mutex<Vec<String>>>,
    key: EcdsaKeyPair,
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes: Routes = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let fake = Fake { port, routes: routes.clone(), asked: asked.clone(), key };
        fake.route("/.well-known/openid-configuration", 200, &discovery().to_string());
        let point = fake.key.public_key().as_ref().to_vec();
        let jwk = json!({"kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": "default",
                         "x": base64url(&point[1..33]), "y": base64url(&point[33..65])});
        fake.route("/auth/jwks.json", 200, &json!({"keys": [jwk]}).to_string());
        fake.route("/auth/userinfo", 200, &json!({"sub": "2", "email": ADA, "email_verified": true}).to_string());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve(stream, &routes, &asked);
            }
        });
        fake
    }

    fn via(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn route(&self, path: &str, status: u16, body: &str) {
        self.routes.lock().unwrap().insert(path.to_owned(), (status, body.to_owned()));
    }

    fn asked(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|asked| *asked == path).count()
    }

    /// The token endpoint answers a code with an ID token for `sub` and `email`, answering `nonce`.
    fn answers(&self, sub: &str, email: &str, nonce: &str) {
        let header = json!({"typ": "JWT", "alg": "ES256", "kid": "default"});
        let claims = json!({"iss": ISSUER, "sub": sub, "aud": CLIENT, "nbf": NOW, "iat": NOW, "exp": NOW + 900,
                            "nonce": nonce, "email": email, "email_verified": true});
        let input =
            format!("{}.{}", base64url(header.to_string().as_bytes()), base64url(claims.to_string().as_bytes()));
        let signature = self.key.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
        let id_token = format!("{input}.{}", base64url(signature.as_ref()));
        let answer = json!({"access_token": "access-for-tests", "token_type": "bearer", "expires_in": 3600,
                            "refresh_token": "refresh-for-tests", "id_token": id_token});
        self.route("/auth/token", 200, &answer.to_string());
    }
}

fn serve(mut stream: TcpStream, routes: &Routes, asked: &Mutex<Vec<String>>) {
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
    let answer = routes.lock().unwrap().get(&path).cloned();
    asked.lock().unwrap().push(path);
    let (status, body) = answer.unwrap_or((404, "{}".to_owned()));
    let response = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

/// Stalwart 1.2.3's discovery.
fn discovery() -> Value {
    json!({
        "issuer": ISSUER,
        "authorization_endpoint": format!("{ISSUER}/login"),
        "token_endpoint": format!("{ISSUER}/auth/token"),
        "userinfo_endpoint": format!("{ISSUER}/auth/userinfo"),
        "jwks_uri": format!("{ISSUER}/auth/jwks.json"),
        "end_session_endpoint": format!("{ISSUER}/auth/logout"),
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "code_challenge_methods_supported": ["S256"],
    })
}

/// An install, its people and its front, on the fake provider.
struct Installed {
    _dir: tempfile::TempDir,
    fake: Fake,
    clock: Arc<TestClock>,
    front: Arc<Front>,
    runtime: tokio::runtime::Runtime,
}

impl Installed {
    fn new() -> Installed {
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
        let dist: PathBuf = dir.path().join("dist");
        fs::create_dir(&dist).unwrap();
        fs::write(dist.join("index.html"), "<meta name=\"csrf\" content=\"__CSRF_TOKEN__\">").unwrap();
        let clock = Arc::new(TestClock(AtomicI64::new(NOW * 1_000_000)));
        let install: Arc<Install> = Arc::default();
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
            environment: Environment::from_pairs([]),
            install,
            key_file,
            dist,
            own: Own::with_public(8721, PublicName::parse(WEBMAIL).unwrap()),
            seams,
            workers: false,
            reach: Reach::system(Vec::new()),
        };
        let people = Arc::new(People::open(parts).unwrap());
        let fake = Fake::start();
        let front = Arc::new(
            Front::new(FrontParts {
                people,
                sign_in: SignIn {
                    issuer: ISSUER.to_owned(),
                    via: fake.via(),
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
        Installed { _dir: dir, fake, clock, front, runtime }
    }

    fn ask(&self, request: Request<Body>) -> Response<Body> {
        let front = self.front.clone();
        self.runtime.block_on(async move { front.answer(request).await })
    }

    /// Ada signed in as `sub` with `email`, from a browser holding `cookie` (a session's, or none): the callback's
    /// answer.
    fn sign_in_as(&self, sub: &str, email: &str, cookie: Option<&str>) -> Response<Body> {
        self.sign_in_from("/auth/login?next=/all", sub, email, cookie)
    }

    /// The same, the sign-in begun at `login`.
    fn sign_in_from(&self, login: &str, sub: &str, email: &str, cookie: Option<&str>) -> Response<Body> {
        self.sign_in_by(None, login, sub, email, cookie)
    }

    /// The same, each request as the install's proxy passes it from `client` (or naming no address).
    fn sign_in_by(
        &self,
        client: Option<&str>,
        login: &str,
        sub: &str,
        email: &str,
        cookie: Option<&str>,
    ) -> Response<Body> {
        let ask = |request: Request<Body>| self.ask(from(client, request));
        let login = ask(navigate(login, &[]));
        assert_eq!(login.status(), 302);
        let flow = set_cookies(&login);
        let query = query_of(location(&login).as_str());
        self.fake.answers(sub, email, &query["nonce"]);
        let mut cookies: Vec<(String, String)> =
            flow.iter().filter(|(_, value)| !value.is_empty()).map(|(n, v)| (n.clone(), v.clone())).collect();
        if let Some(session) = cookie {
            cookies.push((COOKIE.to_owned(), session.to_owned()));
        }
        let pairs: Vec<(&str, &str)> = cookies.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let callback =
            format!("/auth/callback?code=code-for-tests&state={}&iss=https%3A%2F%2Fmail.example.test", query["state"]);
        ask(navigate(&callback, &pairs))
    }

    /// Ada signed in: her session's id.
    fn signed_in(&self) -> String {
        let callback = self.sign_in_as("2", ADA, None);
        assert_eq!(callback.status(), 200, "{:?}", callback.headers());
        session_of(&callback).unwrap()
    }

    fn body(&self, response: Response<Body>) -> String {
        let bytes = self.runtime.block_on(axum::body::to_bytes(response.into_body(), 1 << 20)).unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }
}

/// `request` as the install's proxy passes it from `client`, or as it came when that names none.
fn from(client: Option<&str>, mut request: Request<Body>) -> Request<Body> {
    if let Some(client) = client {
        request.headers_mut().insert(mm_server::front::CLIENT, client.parse().unwrap());
    }
    request
}

/// A top-level navigation by the public name, carrying `cookies`.
fn navigate(path: &str, cookies: &[(&str, &str)]) -> Request<Body> {
    request(
        Method::GET,
        path,
        cookies,
        &[("sec-fetch-site", "none"), ("sec-fetch-mode", "navigate"), ("sec-fetch-dest", "document")],
    )
}

/// The page's own fetch by the public name, carrying `cookies`.
fn fetch(method: Method, path: &str, cookies: &[(&str, &str)], more: &[(&str, &str)]) -> Request<Body> {
    let mut headers = vec![("sec-fetch-site", "same-origin"), ("sec-fetch-mode", "cors"), ("sec-fetch-dest", "empty")];
    headers.extend_from_slice(more);
    request(method, path, cookies, &headers)
}

fn request(method: Method, path: &str, cookies: &[(&str, &str)], headers: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path).header("host", WEBMAIL);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if !cookies.is_empty() {
        let cookie: Vec<String> = cookies.iter().map(|(n, v)| format!("{n}={v}")).collect();
        builder = builder.header("cookie", cookie.join("; "));
    }
    builder.body(Body::empty()).unwrap()
}

fn header(response: &Response<Body>, name: &str) -> Option<String> {
    response.headers().get(name).map(|v| v.to_str().unwrap().to_owned())
}

fn location(response: &Response<Body>) -> String {
    header(response, "location").unwrap()
}

fn set_cookie_lines(response: &Response<Body>) -> Vec<String> {
    response.headers().get_all("set-cookie").iter().map(|v| v.to_str().unwrap().to_owned()).collect()
}

/// Each cookie the answer sets, by name, with its value.
fn set_cookies(response: &Response<Body>) -> HashMap<String, String> {
    set_cookie_lines(response)
        .iter()
        .filter_map(|line| line.split(';').next()?.split_once('=').map(|(n, v)| (n.to_owned(), v.to_owned())))
        .collect()
}

fn session_of(response: &Response<Body>) -> Option<String> {
    set_cookies(response).get(COOKIE).filter(|v| !v.is_empty()).cloned()
}

/// The one cookie a sign-in begun keeps, by name, with its value: its state, nonce, verifier and next, by `.`.
fn flow_of(login: &Response<Body>) -> (String, Vec<String>) {
    let cookies = set_cookies(login);
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    let (name, value) = cookies.into_iter().next().unwrap();
    let parts = value.splitn(4, '.').map(str::to_owned).collect();
    (name, parts)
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

#[test]
fn a_sign_in_goes_to_the_issuers_public_origin_with_short_lived_host_cookies() {
    let installed = Installed::new();
    let login = installed.ask(navigate("/auth/login?next=%2Fall", &[]));
    assert_eq!(login.status(), 302);
    let to = location(&login);
    assert!(to.starts_with("https://mail.example.test/login?"), "{to}");
    let query = query_of(&to);
    assert_eq!(query["client_id"], CLIENT);
    assert_eq!(query["redirect_uri"], "https://webmail.example.test/auth/callback");
    assert_eq!(query["code_challenge_method"], "S256");
    let lines = set_cookie_lines(&login);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].ends_with("; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=600"), "{}", lines[0]);
    let (name, kept) = flow_of(&login);
    assert!(name.starts_with("__Host-mm_flow_") && name.len() == "__Host-mm_flow_".len() + 16, "{name}");
    assert!(!name.contains(&query["state"]), "{name}");
    assert_eq!(kept[0], query["state"]);
    assert_eq!((kept[1].len(), kept[2].len()), (43, 43));
    assert_eq!(kept[3], "/all");
    assert_eq!(header(&login, "cache-control").as_deref(), Some("no-store"));
    // Discovery went to the back channel.
    assert_eq!(installed.fake.asked("/.well-known/openid-configuration"), 1);
}

#[test]
fn a_next_that_leaves_this_server_is_dropped() {
    let installed = Installed::new();
    for next in ["https://elsewhere.example.test/", "//elsewhere.example.test/", "/auth/logout", "/a%22b"] {
        let login = installed.ask(navigate(&format!("/auth/login?next={next}"), &[]));
        assert_eq!(login.status(), 302);
        assert_eq!(flow_of(&login).1[3], "", "{next}");
    }
}

#[test]
fn the_page_a_return_goes_on_to_writes_its_paths_ampersands_as_ampersands() {
    let installed = Installed::new();
    let callback = installed.sign_in_from("/auth/login?next=%2Fsearch%3Fq%3Da%26lt%3D1", "2", ADA, None);
    assert_eq!(callback.status(), 200);
    assert_eq!(header(&callback, "content-security-policy").as_deref(), Some("default-src 'none'"));
    let body = installed.body(callback);
    assert!(body.contains("url=/search?q=a&amp;lt=1\""), "{body}");
    // A character reference can't be written: its `#` isn't taken.
    let numeric = installed.sign_in_from("/auth/login?next=/%26%2347elsewhere.example.test", "2", ADA, None);
    assert_eq!(numeric.status(), 303);
    assert_eq!(location(&numeric), "/");
}

#[test]
fn a_return_signs_in_with_a_host_cookie_and_goes_on_to_the_page_it_began_on() {
    let installed = Installed::new();
    let callback = installed.sign_in_as("2", ADA, None);
    assert_eq!(callback.status(), 200);
    assert_eq!(header(&callback, "cache-control").as_deref(), Some("no-store"));
    let line = set_cookie_lines(&callback).into_iter().find(|line| line.starts_with(&format!("{COOKIE}="))).unwrap();
    assert!(line.ends_with("; Path=/; Secure; HttpOnly; SameSite=Lax"), "{line}");
    assert!(!line.contains("Max-Age"), "{line}");
    // The sign-in's own cookie is cleared.
    let flows: Vec<(String, String)> =
        set_cookies(&callback).into_iter().filter(|(name, _)| name.starts_with("__Host-mm_flow_")).collect();
    assert_eq!(flows.len(), 1, "{flows:?}");
    assert_eq!(flows[0].1, "");
    let body = installed.body(callback);
    assert!(body.contains("url=/all"), "{body}");
    // The session answers: the page holds its CSRF token.
    let id = set_cookies(&installed.sign_in_as("2", ADA, None))[COOKIE].clone();
    let csrf = installed.front.sessions().find(&id).unwrap().csrf;
    let page = installed.ask(navigate("/", &[(COOKIE, &id)]));
    assert_eq!(page.status(), 200);
    assert_eq!(header(&page, "cache-control").as_deref(), Some("no-store"));
    assert!(installed.body(page).contains(&csrf));
}

#[test]
fn the_page_may_post_its_sign_out_form_here_and_on_to_the_providers_sign_out_and_nowhere_else() {
    let installed = Installed::new();
    let id = set_cookies(&installed.sign_in_as("2", ADA, None))[COOKIE].clone();
    let page = installed.ask(navigate("/all", &[(COOKIE, &id)]));
    assert_eq!(page.status(), 200);
    let policy = header(&page, "content-security-policy").unwrap();
    assert_eq!(policy, perimeter::webmail_page_policy(ISSUER));
    assert!(policy.contains("form-action 'self' https://mail.example.test;"), "{policy}");
    assert_ne!(policy, perimeter::page_policy());
    // Its form's POST says its Origin, which a page under `no-referrer` would send as `null`; the API's answers keep it.
    assert_eq!(header(&page, "referrer-policy").as_deref(), Some("same-origin"));
    let api = installed.ask(fetch(Method::GET, "/api/accounts", &[(COOKIE, &id)], &[]));
    assert_eq!(api.status(), 200);
    assert_eq!(header(&api, "referrer-policy").as_deref(), Some("no-referrer"));
    assert_eq!(header(&api, "content-security-policy"), None);
}

#[test]
fn a_return_without_a_next_goes_home() {
    let installed = Installed::new();
    let login = installed.ask(navigate("/auth/login", &[]));
    let flow = set_cookies(&login);
    let query = query_of(&location(&login));
    installed.fake.answers("2", ADA, &query["nonce"]);
    let cookies: Vec<(&str, &str)> =
        flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let callback = installed.ask(navigate(&format!("/auth/callback?code=c&state={}", query["state"]), &cookies));
    assert_eq!(callback.status(), 303);
    assert_eq!(location(&callback), "/");
    assert!(session_of(&callback).is_some());
}

#[test]
fn a_return_whose_state_isnt_the_cookies_is_refused() {
    let installed = Installed::new();
    let login = installed.ask(navigate("/auth/login", &[]));
    let flow = set_cookies(&login);
    let query = query_of(&location(&login));
    installed.fake.answers("2", ADA, &query["nonce"]);
    let cookies: Vec<(&str, &str)> =
        flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let forged = installed.ask(navigate("/auth/callback?code=c&state=forged", &cookies));
    assert_eq!(forged.status(), 400);
    assert!(session_of(&forged).is_none());
    // No cookie at all: refused too, and the code never exchanged.
    let bare = installed.ask(navigate(&format!("/auth/callback?code=c&state={}", query["state"]), &[]));
    assert_eq!(bare.status(), 400);
    assert_eq!(installed.fake.asked("/auth/token"), 0);
}

#[test]
fn sign_ins_begun_in_two_tabs_each_come_back() {
    let installed = Installed::new();
    let first = installed.ask(navigate("/auth/login?next=/first", &[]));
    let second = installed.ask(navigate("/auth/login?next=/second", &[]));
    let (first_name, first_kept) = flow_of(&first);
    let (second_name, second_kept) = flow_of(&second);
    assert_ne!(first_name, second_name);
    // The browser holds both; the first tab's return comes back first, and to its own page.
    let both = [(first_name.as_str(), first_kept.join(".")), (second_name.as_str(), second_kept.join("."))];
    let cookies: Vec<(&str, &str)> = both.iter().map(|(n, v)| (*n, v.as_str())).collect();
    for (login, next) in [(&first, "/first"), (&second, "/second")] {
        let query = query_of(&location(login));
        installed.fake.answers("2", ADA, &query["nonce"]);
        let back = installed.ask(navigate(&format!("/auth/callback?code=c&state={}", query["state"]), &cookies));
        assert_eq!(back.status(), 200, "{next}");
        assert!(installed.body(back).contains(&format!("url={next}\"")), "{next}");
    }
    // A state with another's cookie isn't its sign-in.
    let first_state = query_of(&location(&first))["state"].clone();
    let (first_value, second_value) = (first_kept.join("."), second_kept.join("."));
    for cookies in [[(second_name.as_str(), first_value.as_str())], [(first_name.as_str(), second_value.as_str())]] {
        let refused = installed.ask(navigate(&format!("/auth/callback?code=c&state={first_state}"), &cookies));
        assert_eq!(refused.status(), 400);
    }
}

#[test]
fn without_a_session_the_api_asks_to_sign_in_and_a_page_goes_to_sign_in() {
    let installed = Installed::new();
    let api = installed.ask(fetch(Method::GET, "/api/folders", &[], &[]));
    assert_eq!(api.status(), 401);
    assert_eq!(header(&api, "cache-control").as_deref(), Some("no-store"));
    let problem: Value = serde_json::from_str(&installed.body(api)).unwrap();
    assert_eq!(problem["type"], "/problems/sign-in");
    assert_eq!(problem["login"], "/auth/login");
    let events = installed.ask(fetch(Method::GET, "/api/events", &[], &[]));
    assert_eq!(events.status(), 401);
    let page = installed.ask(navigate("/all?q=1", &[]));
    assert_eq!(page.status(), 302);
    assert_eq!(location(&page), "/auth/login?next=/all%3Fq%3D1");
    let home = installed.ask(navigate("/", &[]));
    assert_eq!(location(&home), "/auth/login");
    // A cookie naming no session is no session.
    let stale = installed.ask(fetch(Method::GET, "/api/folders", &[(COOKIE, &"x".repeat(43))], &[]));
    assert_eq!(stale.status(), 401);
}

#[test]
fn sign_out_is_a_post_carrying_the_sessions_token() {
    let installed = Installed::new();
    let get = installed.ask(navigate("/auth/logout", &[]));
    assert_eq!(get.status(), 405);
    assert_eq!(header(&get, "allow").as_deref(), Some("POST"));

    let ada = installed.signed_in();
    let other = installed.signed_in();
    let other_csrf = installed.front.sessions().find(&other).unwrap().csrf;
    let origin = format!("https://{WEBMAIL}");
    let without = installed.ask(fetch(Method::POST, "/auth/logout", &[(COOKIE, &ada)], &[("origin", &origin)]));
    assert_eq!(without.status(), 403);
    let theirs = installed.ask(fetch(
        Method::POST,
        "/auth/logout",
        &[(COOKIE, &ada)],
        &[("origin", &origin), ("x-csrf-token", &other_csrf)],
    ));
    assert_eq!(theirs.status(), 403);
    assert!(installed.front.sessions().find(&ada).is_some());

    let csrf = installed.front.sessions().find(&ada).unwrap().csrf;
    let out = installed.ask(fetch(
        Method::POST,
        "/auth/logout",
        &[(COOKIE, &ada)],
        &[("origin", &origin), ("x-csrf-token", &csrf)],
    ));
    assert_eq!(out.status(), 303);
    let to = location(&out);
    assert!(to.starts_with("https://mail.example.test/auth/logout?"), "{to}");
    assert_eq!(query_of(&to)["post_logout_redirect_uri"], "https://webmail.example.test/");
    let line = set_cookie_lines(&out).into_iter().find(|line| line.starts_with(&format!("{COOKIE}="))).unwrap();
    assert_eq!(line, format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"));
    assert!(installed.front.sessions().find(&ada).is_none());
    let after = installed.ask(fetch(Method::GET, "/api/folders", &[(COOKIE, &ada)], &[]));
    assert_eq!(after.status(), 401);
    // The other session is still live.
    assert!(installed.front.sessions().find(&other).is_some());
}

#[test]
fn sign_out_is_a_forms_post_carrying_the_sessions_token_in_a_field() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    let csrf = installed.front.sessions().find(&ada).unwrap().csrf;
    let other = installed.signed_in();
    let other_csrf = installed.front.sessions().find(&other).unwrap().csrf;
    let origin = format!("https://{WEBMAIL}");
    // A form's POST is a top-level navigation from the page.
    let form = |body: String, origin: Option<&str>| {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri("/auth/logout")
            .header("host", WEBMAIL)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header("content-type", "application/x-www-form-urlencoded")
            .header("content-length", body.len())
            .header("cookie", format!("{COOKIE}={ada}"));
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        builder.body(Body::from(body)).unwrap()
    };
    for refused in [
        form(String::new(), Some(&origin)),
        form(format!("csrf={other_csrf}"), Some(&origin)),
        form(format!("csrf={csrf}"), None),
        form(format!("csrf={csrf}"), Some("https://elsewhere.example.test")),
    ] {
        assert_eq!(installed.ask(refused).status(), 403);
    }
    assert!(installed.front.sessions().find(&ada).is_some());

    let out = installed.ask(form(format!("csrf={}", csrf.replace('+', "%2B").replace('/', "%2F")), Some(&origin)));
    assert_eq!(out.status(), 303);
    let to = location(&out);
    assert!(to.starts_with("https://mail.example.test/auth/logout?"), "{to}");
    assert_eq!(query_of(&to)["post_logout_redirect_uri"], "https://webmail.example.test/");
    assert_eq!(session_of(&out), None);
    assert!(installed.front.sessions().find(&ada).is_none());
    assert!(installed.front.sessions().find(&other).is_some());
}

#[test]
fn sign_out_from_a_page_whose_session_has_ended_goes_home_and_a_fetch_is_asked_to_sign_in() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    installed.front.sessions().end(&ada);
    let origin = format!("https://{WEBMAIL}");
    let form = Request::builder()
        .method(Method::POST)
        .uri("/auth/logout")
        .header("host", WEBMAIL)
        .header("origin", &origin)
        .header("sec-fetch-site", "same-origin")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("content-length", 10)
        .header("cookie", format!("{COOKIE}={ada}"))
        .body(Body::from("csrf=stale"))
        .unwrap();
    let out = installed.ask(form);
    assert_eq!(out.status(), 303);
    assert_eq!(location(&out), "/");
    let line = set_cookie_lines(&out).into_iter().find(|line| line.starts_with(&format!("{COOKIE}="))).unwrap();
    assert_eq!(line, format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"));

    let fetched = installed.ask(fetch(Method::POST, "/auth/logout", &[(COOKIE, &ada)], &[("origin", &origin)]));
    assert_eq!(fetched.status(), 401);
}

#[test]
fn each_sign_in_rotates_the_session() {
    let installed = Installed::new();
    let first = installed.signed_in();
    let again = installed.sign_in_as("2", ADA, Some(&first));
    let second = session_of(&again).unwrap();
    assert_ne!(first, second);
    assert!(installed.front.sessions().find(&first).is_none());
    assert!(installed.front.sessions().find(&second).is_some());
}

#[test]
fn the_same_subject_with_another_address_is_refused_and_opens_nothing() {
    let installed = Installed::new();
    installed.signed_in();
    let changed = installed.sign_in_as("2", "someone.else@example.test", None);
    assert_eq!(changed.status(), 403);
    assert!(session_of(&changed).is_none());
    assert_eq!(installed.front.sessions().count(), 1);
}

#[test]
fn a_burst_of_failed_returns_closes_the_way_back_for_a_minute() {
    let installed = Installed::new();
    // A return that asks nothing of the provider never counts: no sign-in's cookies, a state that isn't theirs, or
    // the provider's own error. A stranger can't close the way back for everyone with these.
    let login = installed.ask(navigate("/auth/login", &[]));
    let flow = set_cookies(&login);
    let cookies: Vec<(&str, &str)> =
        flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
    for n in 0..21 {
        let forged = match n % 3 {
            0 => navigate("/auth/callback?code=c&state=forged", &[]),
            1 => navigate("/auth/callback?code=c&state=forged", &cookies),
            _ => navigate("/auth/callback?error=access_denied&state=forged", &[]),
        };
        assert_eq!(installed.ask(forged).status(), 400, "return {n}");
    }
    assert_eq!(installed.fake.asked("/auth/token"), 0);
    assert_eq!(installed.sign_in_as("2", ADA, None).status(), 200);
    installed.clock.0.fetch_add(61 * 1_000_000, Ordering::SeqCst);

    // A return whose code the provider refuses counts.
    let mut statuses = Vec::new();
    for _ in 0..14 {
        let login = installed.ask(navigate("/auth/login", &[]));
        let flow = set_cookies(&login);
        let state = query_of(&location(&login))["state"].clone();
        installed.fake.route("/auth/token", 400, "{\"error\":\"invalid_grant\"}");
        let cookies: Vec<(&str, &str)> =
            flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let refused = installed.ask(navigate(&format!("/auth/callback?code=c&state={state}"), &cookies));
        statuses.push(refused.status().as_u16());
    }
    assert_eq!(statuses[0], 400);
    assert_eq!(*statuses.last().unwrap(), 429, "{statuses:?}");
    // Even a good return is turned away while it is closed.
    let closed = installed.sign_in_as("2", ADA, None);
    assert_eq!(closed.status(), 429);
    assert!(header(&closed, "retry-after").is_some());
    installed.clock.0.fetch_add(61 * 1_000_000, Ordering::SeqCst);
    assert_eq!(installed.sign_in_as("2", ADA, None).status(), 200);
}

#[test]
fn failed_returns_from_one_address_close_the_way_back_to_it_alone() {
    let installed = Installed::new();
    let stranger = Some("198.51.100.7");
    // One sign-in begun, its cookie kept and replayed with codes the provider refuses.
    let login = installed.ask(from(stranger, navigate("/auth/login", &[])));
    let flow = set_cookies(&login);
    let state = query_of(&location(&login))["state"].clone();
    let cookies: Vec<(&str, &str)> =
        flow.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
    installed.fake.route("/auth/token", 400, "{\"error\":\"invalid_grant\"}");
    let mut statuses = Vec::new();
    for _ in 0..14 {
        let replayed = navigate(&format!("/auth/callback?code=c&state={state}"), &cookies);
        statuses.push(installed.ask(from(stranger, replayed)).status().as_u16());
    }
    assert_eq!(statuses[0], 400);
    assert_eq!(*statuses.last().unwrap(), 429, "{statuses:?}");
    assert_eq!(installed.sign_in_by(stranger, "/auth/login?next=/all", "2", ADA, None).status(), 429);

    // Someone else, at another address or at none, signs in all the while.
    let ada = installed.sign_in_by(Some("203.0.113.5"), "/auth/login?next=/all", "2", ADA, None);
    assert_eq!(ada.status(), 200);
    assert!(session_of(&ada).is_some());
    assert_eq!(installed.sign_in_as("2", ADA, None).status(), 200);
}

#[test]
fn forged_returns_that_drain_one_address_s_bucket_leave_another_s_return_alone() {
    let installed = Installed::new();
    for _ in 0..40 {
        installed.ask(from(Some("198.51.100.7"), navigate("/auth/callback?state=x&code=x", &[])));
    }
    assert_eq!(installed.ask(from(Some("198.51.100.7"), navigate("/auth/callback?state=x&code=x", &[]))).status(), 429);
    assert_eq!(installed.fake.asked("/auth/token"), 0);
    assert_eq!(installed.sign_in_by(Some("203.0.113.5"), "/auth/login?next=/all", "2", ADA, None).status(), 200);
}

/// The next frame of an event stream, or None once it has ended; it panics if nothing comes within ten seconds.
fn next_frame(installed: &Installed, frames: &mut axum::body::BodyDataStream) -> Option<String> {
    installed.runtime.block_on(async {
        let next = std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut *frames), cx));
        tokio::time::timeout(Duration::from_secs(10), next)
            .await
            .unwrap()
            .map(|frame| String::from_utf8_lossy(&frame.unwrap()).into_owned())
    })
}

#[test]
fn someone_the_provider_no_longer_lets_in_has_every_session_and_stream_ended() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    let events = installed.ask(fetch(Method::GET, "/api/events", &[(COOKIE, &ada)], &[]));
    assert_eq!(events.status(), 200);
    let mut frames = events.into_body().into_data_stream();
    assert!(next_frame(&installed, &mut frames).is_some());

    // Still there: nothing ends.
    let front = installed.front.clone();
    assert_eq!(installed.runtime.block_on(async move { front.check_liveness().await }), 0);
    assert!(installed.front.sessions().find(&ada).is_some());

    // Disabled: refused.
    installed.fake.route("/auth/userinfo", 403, "{\"type\":\"about:blank\",\"status\":403}");
    let front = installed.front.clone();
    assert_eq!(installed.runtime.block_on(async move { front.check_liveness().await }), 1);
    assert!(installed.front.sessions().find(&ada).is_none());
    let mut ended = false;
    for _ in 0..10 {
        if next_frame(&installed, &mut frames).is_none() {
            ended = true;
            break;
        }
    }
    assert!(ended, "the event stream outlived its session");
    let after = installed.ask(fetch(Method::GET, "/api/folders", &[(COOKIE, &ada)], &[]));
    assert_eq!(after.status(), 401);
    let person = installed.front.people().id(ISSUER, "2");
    assert!(installed.front.people().get(&person).is_none(), "their App is closed");
}

#[test]
fn an_access_token_about_to_end_is_refreshed_before_the_check_and_a_refused_refresh_signs_out() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    installed.clock.0.fetch_add(3_590 * 1_000_000, Ordering::SeqCst);
    installed.fake.route("/auth/token", 400, "{\"error\":\"invalid_grant\"}");
    let front = installed.front.clone();
    assert_eq!(installed.runtime.block_on(async move { front.check_liveness().await }), 1);
    assert!(installed.front.sessions().find(&ada).is_none());
    assert_eq!(installed.fake.asked("/auth/userinfo"), 0);
}

#[test]
fn an_unreachable_provider_signs_no_one_out() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    installed.fake.route("/auth/userinfo", 500, "{}");
    let front = installed.front.clone();
    assert_eq!(installed.runtime.block_on(async move { front.check_liveness().await }), 0);
    assert!(installed.front.sessions().find(&ada).is_some());
}

#[test]
fn a_request_by_another_name_or_from_another_site_is_refused_before_any_session() {
    let installed = Installed::new();
    let ada = installed.signed_in();
    let mut foreign = fetch(Method::GET, "/api/folders", &[(COOKIE, &ada)], &[]);
    foreign.headers_mut().insert("host", "elsewhere.example.test".parse().unwrap());
    assert_eq!(installed.ask(foreign).status(), 403);
    let cross = request(Method::GET, "/api/folders", &[(COOKIE, &ada)], &[("sec-fetch-site", "cross-site")]);
    assert_eq!(installed.ask(cross).status(), 403);
    // The provider's way back is a navigation from its own name, which is same-site.
    let back = request(
        Method::GET,
        "/auth/callback?code=c&state=s",
        &[],
        &[("sec-fetch-site", "same-site"), ("sec-fetch-mode", "navigate"), ("sec-fetch-dest", "document")],
    );
    assert_eq!(installed.ask(back).status(), 400);
}

/// A request for the health check by a loopback name, as what watches an install asks it.
fn health_check() -> Request<Body> {
    Request::builder().method(Method::GET).uri("/healthz").header("host", "127.0.0.1:8721").body(Body::empty()).unwrap()
}

#[test]
fn the_health_check_answers_503_until_the_install_has_started_then_counts_with_no_session() {
    let installed = Installed::new();
    let starting = installed.ask(health_check());
    assert_eq!(starting.status(), 503);
    assert_eq!(
        serde_json::from_str::<Value>(&installed.body(starting)).unwrap(),
        json!({"ok": false, "starting": true})
    );
    installed.front.started();
    let ada = installed.signed_in();
    let answered = installed.ask(health_check());
    assert_eq!(answered.status(), 200);
    assert_eq!(header(&answered, "cache-control").as_deref(), Some("no-store"));
    let body = installed.body(answered);
    assert!(!body.contains('@'), "{body}");
    let fared: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((fared["ok"].clone(), fared["people_open"].clone()), (json!(true), json!(1)));
    assert_eq!(fared["people_unopened"], json!(0));
    assert_eq!((fared["sessions"].clone(), fared["watch"].clone()), (json!(1), json!([])));
    // With her session's cookie it is the same answer: the front never hands it to her App.
    let mut hers = health_check();
    hers.headers_mut().insert("cookie", format!("{COOKIE}={ada}").parse().unwrap());
    assert_eq!(installed.ask(hers).status(), 200);
}

#[test]
fn the_health_check_answers_on_a_loopback_name_alone_and_to_a_get_alone() {
    let installed = Installed::new();
    installed.front.started();
    let by_public_name = request(Method::GET, "/healthz", &[], &[]);
    assert_eq!(installed.ask(by_public_name).status(), 403);
    let mut rebound = health_check();
    rebound.headers_mut().insert("host", "rebound.example.test".parse().unwrap());
    assert_eq!(installed.ask(rebound).status(), 403);
    let mut posted = health_check();
    *posted.method_mut() = Method::POST;
    assert_eq!(installed.ask(posted).status(), 405);
    let mut head = health_check();
    *head.method_mut() = Method::HEAD;
    assert_eq!(installed.ask(head).status(), 405);
}
