//! An App with no accounts, for a test that answers requests through `serve` with no socket: a frozen clock, an
//! outside that lets everything through and an empty keychain, and a build that is only a page.

use std::path::Path;
use std::sync::Arc;

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::environment::{Environment, Settings};
use mm_server::{App, Seams};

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

/// The page the build holds: its token and its edition, nothing else.
pub const PAGE: &str = "<meta name=\"csrf\" content=\"__CSRF_TOKEN__\"><meta name=\"build\" content=\"__BUILD__\">";

/// An App over a data directory of its own, served on `port`, which no socket listens on. The directory goes when the
/// second value drops.
pub fn assembled(port: u16) -> (Arc<App>, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("mailmind.config.json"), r#"{"accounts": []}"#).unwrap();
    let key = mm_store::DbKey::from_bytes([0x5e; 32]);
    let store = mm_store::Store::open(&home.path().join("mailmind.db"), &key).unwrap();
    store.set_version(mm_store::schema::VERSION).unwrap();
    drop(store);
    let dist = home.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), PAGE).unwrap();
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", "5e".repeat(32).as_str())]);
    let settings = Settings { home: home.path().to_path_buf() };
    let seams = Seams {
        clock: Arc::new(Frozen),
        outside: Arc::new(Open),
        keychain: Arc::new(Empty),
        sanitizer: Arc::new(mm_server::real::Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        sign_in: mm_server::account_tokens::SignInApps::default(),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let app = App::assemble(&environment, &settings, dist, port, &seams).unwrap();
    (Arc::new(app), home)
}
