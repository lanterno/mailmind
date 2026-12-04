//! #33, stated as intended: an account's password is read from the login Keychain at each login, and no copy is kept
//! for the process.
//!
//! A login is rare: each account keeps its connections (the kept one, IDLE's), so one happens when a connection is
//! made again, and the read (one run of `/usr/bin/security`, tens of milliseconds) is small beside the login it comes
//! before. Reading each time buys two things. A password changed in the Keychain by anything, another MailMind
//! process or Keychain Access, which writes no new version into the config, is the one the next login sends, with no
//! restart; a kept copy would go on sending the old one, and each refusal doubles the hold on the account's logins.
//! And the process holds a mail password only for as long as a login takes, where a kept copy would hold every
//! account's for as long as it runs. What is kept for the process is what is asked for far more often, or costs a
//! person a prompt: an AI provider's key (`KeychainReads`), a 1Password read (`OpReads`), the Bridge's password.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mm_accounts::Directory;
use mm_accounts::keychain_reads::KeychainReads;
use mm_accounts::ports::ConfigFile;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Secret};
use serde_json::{Map, Value, json};

const ADA: &str = "ada@example.test";
const ITEM: &str = "account:ada@example.test";

#[derive(Debug)]
struct File(Map<String, Value>);

impl ConfigFile for File {
    fn read(&self) -> Result<Map<String, Value>, Fault> {
        Ok(self.0.clone())
    }

    fn write(&self, _raw: &Map<String, Value>) -> Result<(), Fault> {
        Ok(())
    }
}

/// A Keychain that counts how often it is asked.
#[derive(Debug, Default)]
struct Counted {
    held: Mutex<HashMap<String, String>>,
    asked: AtomicUsize,
}

impl Keychain for Counted {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(self.held.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.held.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }
}

#[derive(Debug)]
struct At(Moment);

impl Clock for At {
    fn now(&self) -> Moment {
        self.0
    }
}

#[test]
fn each_login_reads_the_keychain_so_a_password_changed_there_is_the_next_one_sent() {
    let Value::Object(raw) = json!({"accounts": [{"email": ADA, "type": "imap", "host": "imap.example.test",
                                                  "credential": {"keychain": ITEM, "version": 1}}]})
    else {
        unreachable!()
    };
    let keychain = Arc::new(Counted::default());
    keychain.put(ITEM, &Secret::new("app-password-1".to_owned())).unwrap();
    // As the server wires it: the reads kept for the Assistant's key are the Directory's to forget, never to read an
    // account's password through.
    let directory =
        Directory::new(Arc::new(File(raw)), keychain.clone(), Arc::new(At(Moment::from_micros(1_793_620_800_000_000))))
            .reading_keychain(Arc::new(KeychainReads::new(keychain.clone())));
    let account = directory.get(ADA).unwrap().unwrap();

    assert_eq!(directory.password(&account).unwrap().expose(), "app-password-1");
    assert_eq!(directory.password(&account).unwrap().expose(), "app-password-1");
    assert_eq!(keychain.asked.load(Ordering::SeqCst), 2, "one read for each login");

    // Changed in the Keychain itself, by Keychain Access or another process: the config names the same version.
    keychain.put(ITEM, &Secret::new("app-password-2".to_owned())).unwrap();
    assert_eq!(directory.password(&account).unwrap().expose(), "app-password-2");
    assert_eq!(keychain.asked.load(Ordering::SeqCst), 3);
}
