//! A webmail person's App, assembled in `Mode::Person`: it reads no 1Password, no variable a credential names and no
//! Bridge password the environment gives, and it sees none of the install's secrets, so its database's key is its
//! own keychain's, never `MAILMIND_DB_KEY`. The same home assembled for the desktop reads them all, as it always did.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mm_accounts::credential::DATABASE_KEY_ITEM;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, Settings};
use mm_server::perimeter::Own;
use mm_server::real::Sanitizing;
use mm_server::{App, Seams};

const NOT_READ_HERE: Fault = Fault::new("CredentialNotReadHere");
const INSTALL_DB_KEY: &str = "5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e";

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

/// Opens any file and reaches any host, but runs no program, and remembers each it was asked to run.
#[derive(Debug, Default)]
struct NoPrograms {
    asked: Mutex<Vec<String>>,
}

impl Outside for NoPrograms {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, program: &str) -> Result<(), Tripped> {
        self.asked.lock().unwrap().push(program.to_owned());
        Err(Tripped(program.to_owned()))
    }
}

/// A keychain in memory.
#[derive(Debug, Default)]
struct Held(Mutex<HashMap<String, String>>);

impl Keychain for Held {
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

fn account(email: &str, credential: &str) -> String {
    format!(
        r#"{{"email": "{email}", "type": "imap", "host": "127.0.0.1", "port": 1143, "starttls": true,
            "smtp_host": "127.0.0.1", "smtp_port": 1025, "smtp_starttls": true, "credential": {credential}}}"#
    )
}

/// The install's environment, with a secret for every reader a person's App must not have.
fn install_environment() -> Environment {
    Environment::from_pairs([
        ("MAILMIND_DB_KEY", INSTALL_DB_KEY),
        ("ADA_PASSWORD", "ada-app-password"),
        ("MAILMIND_PROTON_BRIDGE_PASS", "the-bridge-password"),
        ("MAILMIND_PROTON_OP_ITEM", "Proton Bridge"),
        ("ANTHROPIC_API_KEY", "sk-ant-not-a-real-key"),
        ("PATH", "/usr/bin:/bin"),
    ])
}

struct Assembled {
    app: App,
    outside: Arc<NoPrograms>,
    keychain: Arc<Held>,
    _home: tempfile::TempDir,
}

fn assemble(mode: Mode) -> Assembled {
    let home = tempfile::tempdir().unwrap();
    let accounts = [
        account("ada@example.test", r#"{"env": "ADA_PASSWORD"}"#),
        account("bob@example.test", r#"{"op": "op://Private/Bob/password"}"#),
        account("cy@example.test", r#"{"proton_bridge": true}"#),
    ];
    let config = format!(r#"{{"accounts": [{}]}}"#, accounts.join(","));
    std::fs::write(home.path().join("mailmind.config.json"), config).unwrap();
    let outside = Arc::new(NoPrograms::default());
    let keychain = Arc::new(Held::default());
    let seams = Seams {
        clock: Arc::new(Frozen),
        outside: outside.clone(),
        keychain: keychain.clone(),
        sanitizer: Arc::new(Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        sign_in: mm_server::account_tokens::SignInApps::default(),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let settings = Settings { home: home.path().to_path_buf() };
    let assembly = Assembly { own: Own::loopback(8721), mode, limit: None, verdicts_by: None };
    let app = App::assemble_with(&install_environment(), &settings, home.path().join("dist"), &assembly, &seams)
        .map_err(|not| not.why)
        .unwrap();
    Assembled { app, outside, keychain, _home: home }
}

fn password(app: &App, email: &str) -> Result<String, Fault> {
    let account = app.directory.get(email).unwrap().unwrap();
    app.directory.password(&account).map(|secret| secret.expose().to_owned())
}

#[test]
fn a_persons_app_reads_no_variable_no_1password_and_no_bridge_password_from_the_environment() {
    let person = assemble(Mode::Person);
    assert_eq!(password(&person.app, "ada@example.test"), Err(NOT_READ_HERE));
    assert_eq!(password(&person.app, "bob@example.test"), Err(NOT_READ_HERE));
    // The Bridge's password is looked for in the person's own keychain alone, which holds none.
    let bridge = password(&person.app, "cy@example.test");
    assert!(bridge.is_err(), "{bridge:?}");
    assert!(person.outside.asked.lock().unwrap().is_empty(), "{:?}", person.outside.asked);
}

#[test]
fn a_persons_database_key_is_its_own_keychains_never_the_installs_variable() {
    let person = assemble(Mode::Person);
    let kept = person.keychain.find(DATABASE_KEY_ITEM).unwrap().unwrap();
    assert_eq!(kept.expose().len(), 64);
    assert_ne!(kept.expose(), INSTALL_DB_KEY);
}

#[test]
fn the_desktops_app_still_reads_each_from_the_environment() {
    let desktop = assemble(Mode::Desktop);
    assert_eq!(password(&desktop.app, "ada@example.test").as_deref(), Ok("ada-app-password"));
    assert_eq!(password(&desktop.app, "cy@example.test").as_deref(), Ok("the-bridge-password"));
    // op is asked for (and refused here), so 1Password is read on the desktop.
    assert!(password(&desktop.app, "bob@example.test").is_err());
    assert!(!desktop.outside.asked.lock().unwrap().is_empty());
    assert!(desktop.keychain.find(DATABASE_KEY_ITEM).unwrap().is_none());
}
