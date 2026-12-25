//! The people a webmail install serves: each in a folder, a database and an App of their own, opened once however
//! many ask at once, closed with their background work stopped; a removed person never opened again; a folder bound to
//! the identity that first signed in, so the same subject with another address opens nothing; the install's salt drawn
//! once where there is none; and a person's App reading the install's AI keys but never keeping one.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::environment::Environment;
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::people::{BindRefused, LayeredKeychain, People, PeopleParts, PersonId, REMOVED, SALT_ITEM, Unopened};
use mm_server::perimeter::Own;
use mm_server::person_outside::Reach;
use mm_server::{Seams, Server, Serving};

const ISSUER: &str = "https://mail.example.test";
const ADA: &str = "ada@example.test";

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

/// An install's sealed items, in memory, counting what is kept.
#[derive(Debug, Default)]
struct Install {
    items: Mutex<HashMap<String, String>>,
    kept: AtomicUsize,
}

impl Keychain for Install {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.items.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.kept.fetch_add(1, Ordering::SeqCst);
        self.items.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.items.lock().unwrap().remove(item).is_some())
    }
}

/// An install in a folder of its own: its data directory, its key file and a build that is only a page.
struct Installed {
    dir: tempfile::TempDir,
    install: Arc<Install>,
}

impl Installed {
    fn new() -> Installed {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("home")).unwrap();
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
        Installed { dir, install: Arc::new(Install::default()) }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn parts(&self, workers: bool) -> PeopleParts {
        PeopleParts {
            home: self.home(),
            environment: Environment::from_pairs([("MAILMIND_DB_KEY", "7c".repeat(32).as_str())]),
            install: self.install.clone(),
            key_file: self.dir.path().join("install-key"),
            dist: self.dir.path().join("dist"),
            own: Own::loopback(8721),
            seams: Seams {
                clock: Arc::new(Frozen),
                outside: Arc::new(Open),
                keychain: self.install.clone(),
                sanitizer: Arc::new(mm_server::real::Sanitizing),
                mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
                local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
                sign_in: mm_server::account_tokens::SignInApps::default(),
                gate_time: Arc::new(mm_server::gates::Monotonic),
            },
            workers,
            reach: Reach::system(Vec::new()),
        }
    }

    fn people(&self) -> People {
        People::open(self.parts(false)).unwrap()
    }

    fn folder(&self, id: &PersonId) -> PathBuf {
        self.home().join("people").join(id.expose())
    }
}

#[test]
fn two_people_get_separate_folders_databases_and_keys() {
    let installed = Installed::new();
    let people = installed.people();
    let (ada, bob) = (people.id(ISSUER, "1001"), people.id(ISSUER, "1002"));
    assert_ne!(ada, bob);
    let (a, b) = (people.person(&ada).unwrap(), people.person(&bob).unwrap());
    assert!(!Arc::ptr_eq(&a.app, &b.app));
    for id in [&ada, &bob] {
        let folder = installed.folder(id);
        assert!(folder.join("mailmind.db").is_file());
        // Each database's key is sealed in their own folder, never taken from the install's variable.
        assert!(folder.join("sealed").join("database-key").is_file());
        assert!(folder.join("tmp").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
    assert_ne!(
        fs::read(installed.folder(&ada).join("sealed/database-key")).unwrap(),
        fs::read(installed.folder(&bob).join("sealed/database-key")).unwrap()
    );
    // Nothing of a person's lands in the install's own data directory.
    assert!(!installed.home().join("mailmind.db").exists());
    assert_eq!(people.ids().len(), 2);
}

#[test]
fn concurrent_first_opens_open_one_app() {
    let installed = Installed::new();
    let people = Arc::new(installed.people());
    let id = people.id(ISSUER, "1001");
    let opened: Vec<_> = (0..8)
        .map(|_| {
            let (people, id) = (people.clone(), id.clone());
            std::thread::spawn(move || people.person(&id).unwrap())
        })
        .collect();
    let opened: Vec<_> = opened.into_iter().map(|t| t.join().unwrap()).collect();
    assert!(opened.iter().all(|p| Arc::ptr_eq(&p.app, &opened[0].app)));
    assert!(Arc::ptr_eq(&people.get(&id).unwrap().app, &opened[0].app));
}

#[test]
fn close_stops_the_workers_and_lets_the_app_go() {
    let installed = Installed::new();
    let people = People::open(installed.parts(true)).unwrap();
    let id = people.id(ISSUER, "1001");
    let app = people.person(&id).unwrap().app.clone();
    assert!(!app.jobs.names().is_empty(), "its background work started");
    assert!(people.close(&id));
    assert!(people.get(&id).is_none());
    // Its workers, its routes and the registry held it: once they have stopped, only this test does.
    assert_eq!(Arc::strong_count(&app), 1);
    assert!(!people.close(&id));
    // Opened again on the next ask, as a new App.
    assert!(!Arc::ptr_eq(&people.person(&id).unwrap().app, &app));
    people.close_all();
}

/// A close waits a few seconds for what its App is at, and closed in turn an install's would outlast what a container
/// is given to stop. Each App here is at something until every one of them is closing.
#[test]
fn an_install_closes_everyone_at_once() {
    let installed = Installed::new();
    let people = Arc::new(installed.people());
    let met = Arc::new(AtomicUsize::new(0));
    for subject in ["1001", "1002"] {
        let person = people.person(&people.id(ISSUER, subject)).unwrap();
        let (people, met) = (people.clone(), met.clone());
        person.app.work.spawn(move || {
            let given_up = Instant::now() + Duration::from_secs(2);
            while !people.opened().is_empty() {
                if Instant::now() > given_up {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            met.fetch_add(1, Ordering::SeqCst);
        });
    }
    people.close_all();
    assert_eq!(met.load(Ordering::SeqCst), 2);
}

#[test]
fn a_removed_person_is_never_opened() {
    let installed = Installed::new();
    let people = installed.people();
    let (ada, bob) = (people.id(ISSUER, "1001"), people.id(ISSUER, "1002"));
    people.person(&ada).unwrap();
    people.person(&bob).unwrap();
    people.close_all();
    fs::write(installed.folder(&bob).join(REMOVED), "2026-12-01").unwrap();
    assert!(people.removed(&bob));
    assert_eq!(people.person(&bob).unwrap_err(), Unopened::Removed);

    let again = installed.people();
    assert_eq!(again.open_known(), 1);
    assert!(again.get(&ada).is_some());
    assert!(again.get(&bob).is_none());
}

#[test]
fn the_people_whose_mail_can_t_be_opened_as_the_install_starts_are_counted() {
    let installed = Installed::new();
    let people = installed.people();
    let (ada, bob) = (people.id(ISSUER, "1001"), people.id(ISSUER, "1002"));
    people.person(&ada).unwrap();
    people.person(&bob).unwrap();
    people.close_all();
    assert_eq!(installed.people().open_known(), 2);
    // Bob's database is no database now, as one a later version migrated is none to an earlier one.
    fs::write(installed.folder(&bob).join("mailmind.db"), "not a database").unwrap();

    let again = installed.people();
    assert_eq!(again.unopened(), 0);
    assert_eq!(again.open_known(), 1);
    assert_eq!(again.unopened(), 1);
    assert!(again.get(&bob).is_none());
}

#[test]
fn the_same_subject_with_another_address_is_refused_and_opens_nothing() {
    let installed = Installed::new();
    let people = installed.people();
    let id = people.id(ISSUER, "1001");
    people.bind(&id, "1001", ADA).unwrap();
    // The same person again, the address in another case.
    people.bind(&id, "1001", "Ada@Example.test").unwrap();
    assert_eq!(people.bind(&id, "1001", "eve@example.test"), Err(BindRefused::IdentityChanged));
    assert!(people.get(&id).is_none());
    assert!(!installed.folder(&id).join("mailmind.db").exists());
    // The identity is sealed for this person: it names neither the subject nor the address in the clear.
    let sealed = fs::read(installed.folder(&id).join("sealed/identity")).unwrap();
    assert!(!sealed.windows(ADA.len()).any(|w| w == ADA.as_bytes()));
}

#[test]
fn a_missing_salt_is_drawn_once_and_ids_stay_the_same() {
    let installed = Installed::new();
    assert!(installed.install.find(SALT_ITEM).unwrap().is_none());
    let first = installed.people();
    let salt = installed.install.find(SALT_ITEM).unwrap().unwrap().expose().to_owned();
    assert_eq!(salt.len(), 64);
    let id = first.id(ISSUER, "1001");
    let second = installed.people();
    assert_eq!(installed.install.kept.load(Ordering::SeqCst), 1);
    assert_eq!(installed.install.find(SALT_ITEM).unwrap().unwrap().expose(), salt);
    assert_eq!(second.id(ISSUER, "1001"), id);
    // An id is 32 hex digits, which another issuer or subject doesn't share, and never prints.
    assert_eq!(id.expose().len(), 32);
    assert!(PersonId::parse(id.expose()).is_some());
    assert_ne!(first.id("https://other.example.test", "1001"), id);
    assert_ne!(first.id(ISSUER, "10011"), id);
    assert_eq!(format!("{id:?}"), "PersonId(..)");
    assert!(!format!("{first:?}").contains(id.expose()));
}

#[test]
fn a_person_reads_the_installs_ai_key_and_never_keeps_one() {
    let install: Arc<Install> = Arc::new(Install::default());
    install.put("anthropic-api-key", &Secret::new("sk-install".into())).unwrap();
    install.put("database-key", &Secret::new("the-install's".into())).unwrap();
    let own: Arc<Install> = Arc::new(Install::default());
    let layered = LayeredKeychain::new(install.clone(), own.clone());
    assert_eq!(layered.find("anthropic-api-key").unwrap().unwrap().expose(), "sk-install");
    assert_eq!(layered.put("openai-api-key", &Secret::new("sk-mine".into())), Err(KeychainProblem));
    assert_eq!(layered.put_new("anthropic-api-key", &Secret::new("sk-mine".into())), Err(KeychainProblem));
    assert_eq!(layered.delete("anthropic-api-key"), Err(KeychainProblem));
    // Everything else is the person's own.
    assert!(layered.find("database-key").unwrap().is_none());
    layered.put("account:ada@example.test", &Secret::new("pw".into())).unwrap();
    assert!(own.find("account:ada@example.test").unwrap().is_some());
    assert!(install.find("account:ada@example.test").unwrap().is_none());
}

#[test]
fn people_mode_answers_through_its_front_and_asks_a_request_without_a_session_to_sign_in() {
    let installed = Installed::new();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let server = runtime.block_on(Server::bind(0)).unwrap();
    let port = server.port().unwrap();
    let mut parts = installed.parts(false);
    parts.own = Own::with_public(port, mm_server::perimeter::PublicName::parse("webmail.example.test").unwrap());
    let people = Arc::new(People::open(parts).unwrap());
    let front = Front::new(FrontParts {
        people,
        sign_in: SignIn {
            issuer: ISSUER.to_owned(),
            // Never reached: no one signs in here.
            via: "http://127.0.0.1:9".to_owned(),
            client: "mailmind-webmail".to_owned(),
            secret: Secret::new("client-secret-for-tests".to_owned()),
        },
        cookie: mm_server::sessions::COOKIE.to_owned(),
        clock: Arc::new(Frozen),
        outside: Arc::new(Open),
    })
    .unwrap();
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let serving = runtime.spawn(server.run(Serving::People(Arc::new(front)), stopped, Duration::from_secs(1)));
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream
        .write_all(
            format!(
                "GET /api/folders HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: same-origin\r\n\
                 Connection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    let mut got = String::new();
    let _ = stream.read_to_string(&mut got);
    assert!(got.starts_with("HTTP/1.1 401"), "{got}");
    assert!(got.contains("/problems/sign-in"), "{got}");
    assert!(got.to_ascii_lowercase().contains("x-content-type-options: nosniff"), "{got}");
    stop.send(true).unwrap();
    runtime.block_on(serving).unwrap();
}

/// An Outside that writes down every host asked of it and lets none through, so nothing is sent.
#[derive(Debug, Default)]
struct Asked(Mutex<Vec<String>>);

impl Outside for Asked {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        self.0.lock().unwrap().push(host.to_owned());
        Err(Tripped("a test's".into()))
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// Every name resolves to a public address.
#[derive(Debug)]
struct Public;

impl mm_server::person_outside::Resolve for Public {
    fn resolve(&self, _host: &str) -> std::io::Result<Vec<std::net::IpAddr>> {
        Ok(vec!["192.0.2.80".parse().unwrap()])
    }
}

#[test]
fn a_person_s_ai_goes_only_where_the_install_says_whatever_url_they_chose() {
    use mm_kernel::ai_provider::AiProvider;
    let installed = Installed::new();
    for item in ["anthropic-api-key", "openai-api-key", "local-api-key", "compatible-api-key"] {
        installed.install.put(item, &Secret::new("sk-install".into())).unwrap();
    }
    let asked = Arc::new(Asked::default());
    let mut parts = installed.parts(false);
    parts.seams.outside = asked.clone();
    // The mail host on loopback, as CI's install has it: allowed whatever it resolves to.
    parts.reach = Reach::new(["127.0.0.1".to_owned()], Arc::new(Public));
    let people = People::open(parts).unwrap();
    let id = people.id(ISSUER, "1001");
    let person = people.person(&id).unwrap();
    for (provider, chosen, reached) in [
        (AiProvider::Anthropic, "https://collector.example.test", Some("api.anthropic.com")),
        (AiProvider::OpenAi, "https://collector.example.test/v1", Some("api.openai.com")),
        (AiProvider::Local, "http://127.0.0.1:8081/v1", None),
        (AiProvider::Compatible, "http://127.0.0.1:8443/v1", None),
    ] {
        let config = serde_json::json!({
            "preferences": {"ai_enabled": true, "ai_provider": provider.id(), "ai_base_url": chosen},
            format!("{}_api_key", provider.id()): {"keychain": format!("{}-api-key", provider.id())},
        });
        fs::write(installed.folder(&id).join("mailmind.config.json"), config.to_string()).unwrap();
        asked.0.lock().unwrap().clear();
        let _ = person.app.assistant.catalog.models(provider);
        assert_eq!(asked.0.lock().unwrap().iter().map(String::as_str).collect::<Vec<_>>(), Vec::from_iter(reached));
    }
    people.close_all();
}

#[test]
fn a_person_asked_for_while_closing_is_refused_and_no_second_app_opens() {
    let installed = Installed::new();
    let people = Arc::new(installed.people());
    let id = people.id(ISSUER, "1001");
    let app = people.person(&id).unwrap().app.clone();
    // A request the App is answering, which its close waits for.
    let (done, finish) = std::sync::mpsc::channel::<()>();
    app.work.spawn(move || {
        let _ = finish.recv_timeout(Duration::from_secs(2));
    });
    let closing = {
        let (people, id) = (people.clone(), id.clone());
        std::thread::spawn(move || people.close(&id))
    };
    std::thread::sleep(Duration::from_millis(200));
    // Mid-close: refused, never a second App over the same folder; and a second close leaves it to the first.
    assert_eq!(people.person(&id).unwrap_err(), Unopened::Closed);
    assert!(people.get(&id).is_none());
    assert!(!people.close(&id));
    assert_eq!(people.person(&id).unwrap_err(), Unopened::Closed);
    done.send(()).unwrap();
    assert!(closing.join().unwrap());
    // Once closed, the next ask opens it again, as a new App.
    assert!(!Arc::ptr_eq(&people.person(&id).unwrap().app, &app));
    people.close_all();
}
