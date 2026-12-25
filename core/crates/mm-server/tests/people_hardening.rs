//! People mode's hardening, as a review of it found it, pinned where no other test does: what a person's App can't
//! reach, what it never sees of the install, how long a session lives as the front answers it, the rate limits on the
//! sign-in and on the admin's changes, who the admin routes take for an admin, and what the install's start leaves
//! closed. Requests are answered in process, with no socket, on a clock the test moves; the provider is never
//! reached. Every person here is fictional.
//!
//! The rest of the review is pinned beside the code it reads: a person's folder, files and hosts in
//! `person_outside.rs`, the variables a person's App sees in `environment.rs`, a session's id, its rotation and its
//! cookies in `sessions.rs` and `front.rs`, the identity a folder is bound to in `people.rs` and `front.rs`, the
//! listings reconcile refuses in `reconcile.rs`; and through the served program, in
//! tests/api/test_http_people_hardening.py and the other `test_http_people*.py`, `test_http_admin.py`.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, Response};
use mm_kernel::ai_provider::AiProvider;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::Seams;
use mm_server::environment::Environment;
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::people::{IDENTITY_CONFLICT, People, PeopleParts, PersonId};
use mm_server::perimeter::{Own, PublicName};
use mm_server::person_outside::{PersonOutside, Reach, Resolve, refused_address};
use mm_server::reconcile::PeopleDirectory;
use mm_server::routes::admin::{CACHED, POSTS_BURST, POSTS_EVERY};
use mm_server::sessions::{COOKIE, IDLE, LIFETIME};
use mm_stalwart::directory::{DirectoryError, Listing, Person as Listed};

const ISSUER: &str = "https://mail.example.test";
const WEBMAIL: &str = "webmail.example.test";
const ADA: &str = "ada@example.test";
const BOB: &str = "bob@example.test";
const CY: &str = "cy@example.test";
/// The test's now, in microseconds since the epoch.
const NOW: i64 = 1_796_525_469_000_000;

/// A clock a test moves.
#[derive(Debug)]
struct TestClock(AtomicI64);

impl TestClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(i64::try_from(by.as_micros()).unwrap(), Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Moment {
        Moment::from_micros(self.0.load(Ordering::SeqCst))
    }
}

/// Opens every file and writes down every host asked of it, letting none through, so nothing is ever sent.
#[derive(Debug, Default)]
struct Asked(Mutex<Vec<String>>);

impl Asked {
    fn hosts(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl Outside for Asked {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        self.0.lock().unwrap().push(host.to_owned());
        Err(Tripped("a test's".into()))
    }

    fn run(&self, program: &str) -> Result<(), Tripped> {
        Err(Tripped(format!("run {program}")))
    }
}

/// An install's sealed items, in memory.
#[derive(Debug, Default)]
struct Install(Mutex<std::collections::HashMap<String, String>>);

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

/// The directory as a test lists it: always whole.
#[derive(Debug, Default)]
struct Directory(Mutex<Vec<Listed>>);

impl Directory {
    fn set(&self, people: Vec<Listed>) {
        *self.0.lock().unwrap() = people;
    }
}

impl PeopleDirectory for Directory {
    fn list(&self) -> Result<Listing, DirectoryError> {
        Ok(Listing { people: self.0.lock().unwrap().clone(), complete: true })
    }
}

fn listed(sub: &str, email: &str, admin: bool, disabled: bool) -> Listed {
    Listed { sub: sub.to_owned(), email: email.to_owned(), admin, disabled, used: 0, quota: None }
}

/// An install in a folder of its own: its data directory, its key file, a build that is only a page, and `environment`
/// for the install's.
struct Installed {
    dir: tempfile::TempDir,
    clock: Arc<TestClock>,
    install: Arc<Install>,
    asked: Arc<Asked>,
    people: Arc<People>,
}

impl Installed {
    fn new(environment: Environment) -> Installed {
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
        let clock = Arc::new(TestClock(AtomicI64::new(NOW)));
        let install: Arc<Install> = Arc::default();
        let asked: Arc<Asked> = Arc::default();
        let seams = Seams {
            clock: clock.clone(),
            outside: asked.clone(),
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
            install: install.clone(),
            key_file,
            dist,
            own: Own::with_public(8721, PublicName::parse(WEBMAIL).unwrap()),
            seams,
            workers: false,
            reach: Reach::new(Vec::new(), Arc::new(Public)),
        };
        let people = Arc::new(People::open(parts).unwrap());
        Installed { dir, clock, install, asked, people }
    }

    fn folder(&self, id: &PersonId) -> PathBuf {
        self.dir.path().join("home/people").join(id.expose())
    }
}

/// Every name resolves to a public address.
#[derive(Debug)]
struct Public;

impl Resolve for Public {
    fn resolve(&self, _host: &str) -> std::io::Result<Vec<IpAddr>> {
        Ok(vec!["192.0.2.80".parse().unwrap()])
    }
}

/// An install's front over `installed`'s people, its provider never reached: its back channel is a host the
/// process's outside refuses.
struct Fronted {
    installed: Installed,
    front: Arc<Front>,
    runtime: tokio::runtime::Runtime,
}

impl Fronted {
    fn new() -> Fronted {
        let installed = Installed::new(Environment::from_pairs([]));
        let front = Front::new(FrontParts {
            people: installed.people.clone(),
            sign_in: SignIn {
                issuer: ISSUER.to_owned(),
                via: "http://127.0.0.1:9".to_owned(),
                client: "mailmind-webmail".to_owned(),
                secret: Secret::new("client-secret-for-tests".to_owned()),
            },
            cookie: COOKIE.to_owned(),
            clock: installed.clock.clone(),
            outside: Arc::new(Asked::default()),
        })
        .unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        Fronted { installed, front: Arc::new(front), runtime }
    }

    fn ask(&self, request: Request<Body>) -> Response<Body> {
        let front = self.front.clone();
        self.runtime.block_on(async move { front.answer(request).await })
    }

    /// A session for whom `sub` names, as a sign-in would begin one: its cookie's value and its CSRF token.
    fn session(&self, sub: &str) -> (String, String) {
        let id = self.installed.people.id(ISSUER, sub);
        let begun = self.front.sessions().begin(id.expose()).unwrap();
        (begun.id.expose().to_owned(), begun.session.csrf)
    }

    fn advance(&self, by: Duration) {
        self.installed.clock.advance(by);
    }
}

impl Drop for Fronted {
    fn drop(&mut self) {
        self.installed.people.close_all();
    }
}

/// A top-level navigation by the public name.
fn navigate(path: &str) -> Request<Body> {
    request(Method::GET, path, None, &[("sec-fetch-site", "none"), ("sec-fetch-mode", "navigate")], None)
}

/// The page's own fetch by the public name, carrying `session`'s cookie.
fn fetch(method: Method, path: &str, session: &str, more: &[(&str, &str)], body: Option<&str>) -> Request<Body> {
    let mut headers = vec![("sec-fetch-site", "same-origin"), ("sec-fetch-mode", "cors"), ("sec-fetch-dest", "empty")];
    headers.extend_from_slice(more);
    request(method, path, Some(session), &headers, body)
}

/// An admin's change, carrying `csrf` (or none) and this server's Origin.
fn change(path: &str, session: &str, csrf: Option<&str>, body: &str) -> Request<Body> {
    let origin = format!("https://{WEBMAIL}");
    let mut more = vec![("origin", origin.as_str()), ("content-type", "application/json")];
    if let Some(csrf) = csrf {
        more.push(("x-csrf-token", csrf));
    }
    fetch(Method::POST, path, session, &more, Some(body))
}

fn request(
    method: Method,
    path: &str,
    session: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path).header("host", WEBMAIL);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if let Some(session) = session {
        builder = builder.header("cookie", format!("{COOKIE}={session}"));
    }
    match body {
        Some(body) => builder.header("content-length", body.len()).body(Body::from(body.to_owned())).unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

fn header(response: &Response<Body>, name: &str) -> Option<String> {
    response.headers().get(name).map(|v| v.to_str().unwrap().to_owned())
}

const SECOND: Duration = Duration::from_secs(1);

// ── what a person's App reaches ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_blocks_iana_keeps_from_the_internet_and_the_local_use_nat64_prefix_are_refused() {
    for refused in [
        "192.0.0.1",
        "192.0.0.170",
        "198.18.0.1",
        "198.19.255.254",
        "240.0.0.1",
        "254.1.2.3",
        // A refused IPv4 address carried in a translated IPv6 one (::ffff:0:a.b.c.d).
        "::ffff:0:a9fe:a9fe",
        "::ffff:0:7f00:1",
        // Through a NAT64 of the install's own network, to wherever it translates.
        "64:ff9b:1::a9fe:a9fe",
        "64:ff9b:1::cb00:7107",
        // The discard prefix.
        "100::1",
    ] {
        assert!(refused_address(refused.parse().unwrap()), "{refused}");
    }
    for public in ["192.0.0.9", "192.0.0.10", "198.17.255.255", "198.20.0.1", "239.255.255.255", "::ffff:0:cb00:7107"] {
        let refused = refused_address(public.parse().unwrap());
        // Multicast is refused for its own reason; the rest are public.
        assert_eq!(refused, public == "239.255.255.255", "{public}");
    }
}

/// Names resolved as a test says.
#[derive(Debug)]
struct Names(Vec<(&'static str, &'static str)>);

impl Resolve for Names {
    fn resolve(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        let found: Vec<IpAddr> =
            self.0.iter().filter(|(name, _)| *name == host).map(|(_, address)| address.parse().unwrap()).collect();
        Ok(found)
    }
}

#[test]
fn a_name_that_resolves_into_a_reserved_block_is_refused_and_no_one_else_s_folder_or_program_is_reached() {
    let resolver = Names(vec![
        ("unsubscribe.example.test", "203.0.113.7"),
        ("bench.example.test", "198.18.0.5"),
        ("reserved.example.test", "240.0.0.9"),
        ("nat64.example.test", "64:ff9b:1::a00:5"),
        ("half.example.test", "203.0.113.7"),
        ("half.example.test", "198.19.0.1"),
    ]);
    let people = Path::new("/srv/mailmind/people");
    let ada = "0123456789abcdef0123456789abcdef";
    let outside = PersonOutside::new(
        Arc::new(mm_server::real::Unguarded),
        people.join(ada),
        PathBuf::from("/srv/mailmind/dist"),
        Reach::new(["mail.example.test".to_owned()], Arc::new(resolver)),
    );
    assert_eq!(outside.reach("unsubscribe.example.test"), Ok(()));
    for refused in ["bench.example.test", "reserved.example.test", "nat64.example.test", "half.example.test"] {
        assert!(outside.reach(refused).is_err(), "{refused}");
    }
    // Their folder, and no other person's, nor the install's own.
    assert_eq!(outside.open(&people.join(ada).join("mailmind.db")), Ok(()));
    assert!(outside.open(&people.join("fedcba9876543210fedcba9876543210/mailmind.db")).is_err());
    assert!(outside.open(&people.join(ada).join("../fedcba9876543210fedcba9876543210")).is_err());
    assert!(outside.open(Path::new("/srv/mailmind/mailmind.config.json")).is_err());
    assert!(outside.run("op").is_err());
}

// ── what a person's App sees of the install ────────────────────────────────────────────────────────────────────────

#[test]
fn no_install_only_variable_reaches_a_persons_app() {
    let shared = tempfile::tempdir().unwrap();
    let shared_tmp = shared.path().to_str().unwrap().to_owned();
    let installed = Installed::new(Environment::from_pairs([
        ("ANTHROPIC_API_KEY", "sk-ant-install-variable-for-tests"),
        ("MAILMIND_DB_KEY", "7c".repeat(32).as_str()),
        ("MAILMIND_PROTON_BRIDGE_PASS", "bridge-password-for-tests"),
        ("MAILMIND_SIGN_IN_ISSUER", ISSUER),
        ("TMPDIR", shared_tmp.as_str()),
    ]));
    let id = installed.people.id(ISSUER, "1001");
    let person = installed.people.person(&id).unwrap();
    let config = serde_json::json!({"preferences": {"ai_enabled": true, "ai_provider": "anthropic"}});
    fs::write(installed.folder(&id).join("mailmind.config.json"), config.to_string()).unwrap();

    // The install's own ANTHROPIC_API_KEY is no key of the person's: their AI asks no one.
    let refused = person.app.assistant.catalog.models(AiProvider::Anthropic).unwrap_err();
    assert_eq!(refused.said, mm_assistant::catalog::NO_KEY);
    assert_eq!(installed.asked.hosts(), Vec::<String>::new());
    // The install's key, sealed by its admin, is: the same ask now goes to Claude's API.
    installed.install.put("anthropic-api-key", &Secret::new("sk-ant-sealed-for-tests".into())).unwrap();
    let _ = person.app.assistant.catalog.models(AiProvider::Anthropic);
    assert_eq!(installed.asked.hosts(), vec!["api.anthropic.com".to_owned()]);

    // An export is made in their own folder, never in the TMPDIR every person would share; and no snapshot of the
    // database, whose key is the install's to derive.
    assert!(person.app.reading.exports.snapshot().is_err());
    let archive = person.app.reading.exports.archive(mm_store::export::Form::Eml).unwrap();
    assert!(archive.file.starts_with(installed.folder(&id)), "{}", archive.file.display());
    assert_eq!(fs::read_dir(shared.path()).unwrap().count(), 0);
    drop(archive);
    installed.people.close_all();
}

// ── how long a session lives ────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn a_session_ends_after_its_idle_time_and_at_its_lifetime_however_it_is_used() {
    let fronted = Fronted::new();
    let (idle, _) = fronted.session("1001");
    assert_eq!(fronted.ask(fetch(Method::GET, "/api/accounts", &idle, &[], None)).status(), 200);
    fronted.advance(IDLE - SECOND);
    assert_eq!(fronted.ask(fetch(Method::GET, "/api/accounts", &idle, &[], None)).status(), 200);
    fronted.advance(IDLE);
    let ended = fronted.ask(fetch(Method::GET, "/api/accounts", &idle, &[], None));
    assert_eq!(ended.status(), 401);
    assert!(fronted.front.sessions().find(&idle).is_none());

    // Used every eleven hours, it still ends fourteen days after it began.
    let (busy, _) = fronted.session("1001");
    let step = Duration::from_secs(11 * 60 * 60);
    let mut lived = Duration::ZERO;
    while lived + step < LIFETIME {
        fronted.advance(step);
        lived += step;
        assert_eq!(fronted.ask(fetch(Method::GET, "/api/accounts", &busy, &[], None)).status(), 200, "{lived:?}");
    }
    fronted.advance(LIFETIME - lived);
    assert_eq!(fronted.ask(fetch(Method::GET, "/api/accounts", &busy, &[], None)).status(), 401);
}

#[test]
fn an_id_no_sign_in_gave_is_no_session_and_sign_out_is_a_post_alone() {
    let fronted = Fronted::new();
    let (ada, csrf) = fronted.session("1001");
    // An id shaped as this server draws them, but never drawn: planted by someone else, it is nobody's.
    let planted = "A".repeat(43);
    assert_eq!(fronted.ask(fetch(Method::GET, "/api/accounts", &planted, &[], None)).status(), 401);
    // A GET to sign out ends nothing: a link or an image can't sign anyone out.
    let get = fronted.ask(fetch(Method::GET, "/auth/logout", &ada, &[("x-csrf-token", &csrf)], None));
    assert_eq!(get.status(), 405);
    assert_eq!(header(&get, "allow").as_deref(), Some("POST"));
    assert!(fronted.front.sessions().find(&ada).is_some());
}

// ── the rate limits ─────────────────────────────────────────────────────────────────────────────────────────────────

/// `request` as the install's proxy passes it from `address`.
fn from(address: &str, mut request: Request<Body>) -> Request<Body> {
    request.headers_mut().insert(mm_server::front::CLIENT, address.parse().unwrap());
    request
}

#[test]
fn one_address_s_sign_ins_and_returns_are_turned_away_after_a_burst_and_let_in_again_as_its_buckets_refill() {
    let fronted = Fronted::new();
    for (path, before) in [("/auth/login", 503), ("/auth/callback?state=forged&code=forged", 400)] {
        // Each sign-in begun asks the provider, which isn't reached; each forged return is refused.
        for n in 0..30 {
            assert_eq!(fronted.ask(from("192.0.2.10", navigate(path))).status(), before, "{path} {n}");
        }
        let turned = fronted.ask(from("192.0.2.10", navigate(path)));
        assert_eq!(turned.status(), 429, "{path}");
        assert_eq!(header(&turned, "retry-after").as_deref(), Some("2"));
        fronted.advance(2 * SECOND);
        assert_eq!(fronted.ask(from("192.0.2.10", navigate(path))).status(), before, "{path}");
        assert_eq!(fronted.ask(from("192.0.2.10", navigate(path))).status(), 429, "{path}");
    }
}

#[test]
fn one_address_draining_its_buckets_turns_no_other_away() {
    let fronted = Fronted::new();
    for (path, before) in [("/auth/login", 503), ("/auth/callback?state=forged&code=forged", 400)] {
        for _ in 0..31 {
            fronted.ask(from("192.0.2.10", navigate(path)));
        }
        assert_eq!(fronted.ask(from("192.0.2.10", navigate(path))).status(), 429, "{path}");
        // Another address, and a request naming none (one from this machine), still have their own.
        assert_eq!(fronted.ask(from("192.0.2.11", navigate(path))).status(), before, "{path}");
        assert_eq!(fronted.ask(from("::ffff:192.0.2.11", navigate(path))).status(), before, "{path}");
        assert_eq!(fronted.ask(navigate(path)).status(), before, "{path}");
    }
}

#[test]
fn an_ipv6_address_counts_by_its_64_and_an_ipv4_one_mapped_into_ipv6_as_itself() {
    let fronted = Fronted::new();
    let path = "/auth/callback?state=forged&code=forged";
    for n in 0..30 {
        // A network hands out its whole /64: each address in it is the same one's.
        assert_eq!(fronted.ask(from(&format!("2001:db8:1:2::{n:x}"), navigate(path))).status(), 400, "{n}");
    }
    assert_eq!(fronted.ask(from("2001:db8:1:2:ffff::1", navigate(path))).status(), 429);
    assert_eq!(fronted.ask(from("2001:db8:1:3::1", navigate(path))).status(), 400);

    for _ in 0..30 {
        fronted.ask(from("192.0.2.20", navigate(path)));
    }
    assert_eq!(fronted.ask(from("::ffff:192.0.2.20", navigate(path))).status(), 429);
}

// ── who is an admin ─────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn an_admin_is_whom_the_directory_lists_with_the_built_in_admin_role_and_not_disabled() {
    let fronted = Fronted::new();
    let (ada, _) = fronted.session("1");
    let (bob, _) = fronted.session("2");
    let (cy, _) = fronted.session("3");
    let (dan, _) = fronted.session("4");
    let people = |session: &str| fronted.ask(fetch(Method::GET, "/api/admin/people", session, &[], None)).status();
    // With no directory to ask (the install's API key isn't sealed), nobody is taken for an admin.
    assert_eq!(people(&ada), 503);

    let directory = Arc::new(Directory::default());
    directory.set(vec![listed("1", ADA, true, false), listed("2", BOB, false, false), listed("3", CY, true, true)]);
    let _ = fronted.front.admin().watch(directory.clone());
    assert_eq!(people(&ada), 200);
    assert_eq!(people(&bob), 403, "a person without the role");
    assert_eq!(people(&cy), 403, "an admin the directory has disabled");
    assert_eq!(people(&dan), 403, "someone the directory doesn't list");

    // The role taken away counts once what the directory said is no longer kept.
    directory.set(vec![listed("1", ADA, false, false), listed("2", BOB, false, false)]);
    assert_eq!(people(&ada), 200);
    fronted.advance(CACHED);
    assert_eq!(people(&ada), 403);
}

#[test]
fn an_admins_changes_are_turned_away_after_a_burst_and_one_refused_for_its_token_costs_nothing() {
    let fronted = Fronted::new();
    let directory = Arc::new(Directory::default());
    directory.set(vec![listed("1", ADA, true, false)]);
    let _ = fronted.front.admin().watch(directory);
    let (ada, csrf) = fronted.session("1");
    let retention =
        |csrf: Option<&str>| fronted.ask(change("/api/admin/retention", &ada, csrf, "{\"days\": 9}")).status();
    for _ in 0..40 {
        assert_eq!(retention(None), 403);
        assert_eq!(retention(Some("x".repeat(43).as_str())), 403);
    }
    for n in 0..POSTS_BURST {
        assert_eq!(retention(Some(&csrf)), 200, "{n}");
    }
    let turned = fronted.ask(change("/api/admin/retention", &ada, Some(&csrf), "{\"days\": 9}"));
    assert_eq!(turned.status(), 429);
    assert!(header(&turned, "retry-after").is_some());
    fronted.advance(POSTS_EVERY);
    assert_eq!(retention(Some(&csrf)), 200);
    assert_eq!(retention(Some(&csrf)), 429);
    // Another of the admin's sessions has a bucket of its own.
    let (again, again_csrf) = fronted.session("1");
    let other = fronted.ask(change("/api/admin/retention", &again, Some(&again_csrf), "{\"days\": 9}"));
    assert_eq!(other.status(), 200);
}

// ── what the install's start leaves closed ─────────────────────────────────────────────────────────────────────────

#[test]
fn a_person_the_directory_names_by_another_address_stays_closed_as_the_install_starts() {
    let installed = Installed::new(Environment::from_pairs([]));
    let (ada, bob) = (installed.people.id(ISSUER, "1001"), installed.people.id(ISSUER, "1002"));
    installed.people.person(&ada).unwrap();
    installed.people.person(&bob).unwrap();
    installed.people.close_all();
    fs::write(installed.folder(&bob).join(IDENTITY_CONFLICT), "2026-12-01").unwrap();
    assert_eq!(installed.people.open_known(), 1);
    assert!(installed.people.get(&ada).is_some());
    assert!(installed.people.get(&bob).is_none());
    assert_eq!(installed.people.unopened(), 0, "left closed, never counted as failing to open");
    installed.people.close_all();
}
