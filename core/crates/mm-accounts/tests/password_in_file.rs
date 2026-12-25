//! A password a person wrote in `mailmind.config.json` itself, as a plain credential or under a key of the entry's
//! own. The file never holds a secret, so MailMind never uses one written there: the app goes on with every other
//! account, this one says why it has no password and where one goes instead, and nothing shows the secret. Typed in
//! Settings, it is kept in the Keychain and goes from the file.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_accounts::connections::Connections;
use mm_accounts::credential::key_written_in;
use mm_accounts::directory::PLAINTEXT;
use mm_accounts::draft::Draft;
use mm_accounts::login_words::PASSWORD_IN_FILE;
use mm_accounts::ports::{AccountChange, AccountEvents, ConfigFile, LoginProbe, LoginTrouble};
use mm_accounts::presets::Settings;
use mm_accounts::{Account, Directory};
use mm_kernel::ai_provider::AiProvider;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Secret};
use serde_json::{Map, Value, json};

const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";
/// What the file holds where it should hold none: no answer, error or `Debug` may show it.
const WRITTEN: &str = "written-in-the-file-0";

#[derive(Debug)]
struct File(Mutex<Map<String, Value>>);

impl ConfigFile for File {
    fn read(&self) -> Result<Map<String, Value>, Fault> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn write(&self, raw: &Map<String, Value>) -> Result<(), Fault> {
        *self.0.lock().unwrap() = raw.clone();
        Ok(())
    }
}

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

#[derive(Debug)]
struct At(Moment);

impl Clock for At {
    fn now(&self) -> Moment {
        self.0
    }
}

/// A probe that gets as far as the server's does before it sends anything: reading the account's password.
#[derive(Debug)]
struct Probe(Arc<Directory>);

impl LoginProbe for Probe {
    fn saved(&self, account: &Account, _timeout: Duration) -> Result<(), LoginTrouble> {
        self.0.password(account).map(|_| ()).map_err(|fault| LoginTrouble(fault.class))
    }

    fn draft(&self, _draft: &Draft, _timeout: Duration) -> Result<(), LoginTrouble> {
        Ok(())
    }

    fn saved_outgoing(&self, account: &Account, timeout: Duration) -> Result<(), LoginTrouble> {
        self.saved(account, timeout)
    }

    fn draft_outgoing(&self, _draft: &Draft, _timeout: Duration) -> Result<(), LoginTrouble> {
        Ok(())
    }

    fn signed_in(&self, _: &str, _: &Settings, _: &Secret, _: Duration) -> Result<(), LoginTrouble> {
        panic!("nobody signs in here")
    }

    fn signed_in_outgoing(&self, _: &str, _: &Settings, _: &Secret, _: Duration) -> Result<(), LoginTrouble> {
        panic!("nobody signs in here")
    }
}

#[derive(Debug, Default)]
struct Unheard;

impl AccountEvents for Unheard {
    fn publish(&self, _change: AccountChange) {}
}

fn entry(email: &str, with: Value) -> Value {
    let mut entry = json!({"email": email, "type": "imap", "host": "imap.example.test"});
    for (key, value) in with.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry
}

/// Bea, whose password is in the Keychain, as it should be.
fn bea() -> Value {
    entry(BEA, json!({"credential": {"keychain": "account:bea@example.test", "version": 1}}))
}

fn directory(accounts: Value) -> (Arc<Directory>, Arc<File>, Arc<Held>) {
    let Value::Object(raw) = json!({"accounts": accounts}) else { unreachable!() };
    let file = Arc::new(File(Mutex::new(raw)));
    let keychain = Arc::new(Held::default());
    keychain.put("account:bea@example.test", &Secret::new("app-password-1".to_owned())).unwrap();
    let clock = Arc::new(At(Moment::from_micros(1_793_620_800_000_000)));
    (Arc::new(Directory::new(file.clone(), keychain.clone(), clock)), file, keychain)
}

/// Each way a person may write Ada's password into the file.
fn written() -> Vec<Value> {
    vec![
        json!({"credential": WRITTEN}),
        json!({"credential": {"plain": WRITTEN}}),
        json!({"password": WRITTEN}),
        json!({"credential": {}, "app_password": WRITTEN}),
        json!({"credential": {"plain": ""}, "pass": WRITTEN}),
    ]
}

#[test]
fn a_password_written_in_the_file_is_never_read_and_the_account_says_so_while_the_others_log_in() {
    for with in written() {
        let (directory, _, _) = directory(json!([entry(ADA, with.clone()), bea()]));
        // The app goes on: both accounts are there, and the one whose password is where it belongs logs in.
        let accounts = directory.accounts().unwrap();
        assert_eq!(accounts.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), [ADA, BEA], "{with}");
        assert_eq!(directory.password(&accounts[1]).unwrap().expose(), "app-password-1");
        // Ada's is a fault of its own, not a password that was never given.
        assert_eq!(directory.password(&accounts[0]).unwrap_err(), PLAINTEXT, "{with}");
        assert_eq!(PLAINTEXT, Fault::new("PlaintextSecret"));
        assert_eq!(directory.passwords_in_file().unwrap(), 1, "{with}");
        // Nothing the account is carried as, or shown as, holds what was written.
        assert!(!format!("{accounts:?}").contains(WRITTEN), "{with}");
        let listed = directory.listed().unwrap();
        // Shown as written in the file, which the page and the Mac app say, not as no password at all.
        assert_eq!(
            listed["accounts"][0]["credential"],
            json!({"style": "plain", "set": false, "in_file": true}),
            "{with}"
        );
        assert_eq!(listed["accounts"][1]["credential"]["style"], "keychain");
        assert!(!listed.to_string().contains(WRITTEN), "{with}");
    }
}

#[test]
fn a_test_of_its_login_says_where_the_password_goes_and_shows_nothing_of_it() {
    for with in written() {
        let (directory, _, _) = directory(json!([entry(ADA, with.clone()), bea()]));
        let clock = Arc::new(At(Moment::from_micros(1_793_620_800_000_000)));
        let connections =
            Connections::new(directory.clone(), Arc::new(Probe(directory)), Arc::new(Unheard), clock.clone());
        let tested = connections.test(json!({"email": ADA}).as_object().unwrap()).unwrap();
        // To a server it is no password, which is the word both clients know; the sentence says why there is none.
        assert_eq!(
            tested,
            json!({"ok": true, "connect": false, "email": ADA, "error": "no password", "says": PASSWORD_IN_FILE,
                   "link": null}),
            "{with}"
        );
        assert!(PASSWORD_IN_FILE.contains("never uses a password written there"));
        assert!(PASSWORD_IN_FILE.contains("Settings") && PASSWORD_IN_FILE.contains("Keychain"));
        let other = connections.test(json!({"email": BEA}).as_object().unwrap()).unwrap();
        assert_eq!(other["connect"], true, "{with}");
    }
}

#[test]
fn typed_in_settings_it_is_kept_in_the_keychain_and_goes_from_the_file() {
    for with in written() {
        let (directory, file, keychain) = directory(json!([entry(ADA, with.clone()), bea()]));
        let asked = json!({"email": ADA, "credential": {"style": "keychain", "value": "typed-in-settings-0"}});
        let row = directory.update_account(ADA, asked.as_object().unwrap()).unwrap().unwrap();
        assert_eq!(row["credential"], json!({"style": "keychain", "set": true, "item": "account:ada@example.test"}));
        let held = file.read().unwrap();
        assert_eq!(held["accounts"][0]["credential"], json!({"keychain": "account:ada@example.test", "version": 1}));
        assert!(!Value::Object(held).to_string().contains(WRITTEN), "{with}");
        assert_eq!(keychain.find("account:ada@example.test").unwrap().unwrap().expose(), "typed-in-settings-0");
        let ada = directory.get(ADA).unwrap().unwrap();
        assert_eq!(directory.password(&ada).unwrap().expose(), "typed-in-settings-0");
        assert_eq!(directory.passwords_in_file().unwrap(), 0, "{with}");
    }
}

#[test]
fn an_edit_that_gives_no_credential_leaves_the_file_as_its_owner_wrote_it() {
    let (directory, file, _) = directory(json!([entry(ADA, json!({"password": WRITTEN}))]));
    directory.update_account(ADA, json!({"email": ADA, "alias": "Ada"}).as_object().unwrap()).unwrap().unwrap();
    assert_eq!(file.read().unwrap()["accounts"][0]["password"], WRITTEN);
    assert_eq!(directory.passwords_in_file().unwrap(), 1);
}

#[test]
fn one_written_beside_a_credential_that_works_is_counted_and_the_account_logs_in() {
    let mut both = bea();
    both["password"] = json!(WRITTEN);
    let (directory, _, _) = directory(json!([both]));
    let account = directory.get(BEA).unwrap().unwrap();
    // The credential is what MailMind reads, so the account works; the file still holds a secret, which a start
    // warns of.
    assert_eq!(directory.password(&account).unwrap().expose(), "app-password-1");
    assert_eq!(directory.listed().unwrap()["accounts"][0]["credential"]["style"], "keychain");
    assert_eq!(directory.passwords_in_file().unwrap(), 1);
}

#[test]
fn an_empty_one_is_no_password_at_all() {
    for with in [json!({"credential": {"plain": ""}}), json!({"credential": ""}), json!({"password": ""}), json!({})] {
        let (directory, _, _) = directory(json!([entry(ADA, with.clone())]));
        let account = directory.get(ADA).unwrap().unwrap();
        assert_eq!(directory.password(&account).unwrap_err(), Fault::new("NoCredential"), "{with}");
        assert_eq!(directory.passwords_in_file().unwrap(), 0, "{with}");
        // None is written in the file, so none is said to be.
        assert_eq!(directory.listed().unwrap()["accounts"][0]["credential"].get("in_file"), None, "{with}");
    }
}

// -- an AI provider's key written at the top of the file -----------------------------------------------------------

#[test]
fn an_api_key_written_in_the_file_is_counted_and_isnt_kept() {
    for written in [json!(WRITTEN), json!({"plain": WRITTEN})] {
        let (directory, file, _) = directory(json!([bea()]));
        let mut raw = file.read().unwrap();
        raw.insert("anthropic_api_key".into(), written.clone());
        raw.insert("gemini_api_key".into(), written.clone());
        raw.insert("openai_api_key".into(), json!({"keychain": "openai-api-key", "version": 1}));
        file.write(&raw).unwrap();
        // A start warns of the two written in the file, by their count; Settings shows only the one kept.
        assert_eq!(directory.api_keys_in_file().unwrap(), 2, "{written}");
        assert_eq!(directory.api_keys_kept().unwrap(), [AiProvider::OpenAi], "{written}");
        assert!(key_written_in(&written));
    }
}

#[test]
fn an_api_key_named_where_it_belongs_or_empty_isnt_written_in_the_file() {
    let (directory, file, _) = directory(json!([bea()]));
    let mut raw = file.read().unwrap();
    raw.insert("anthropic_api_key".into(), json!({"keychain": "anthropic-api-key", "version": 1}));
    raw.insert("openai_api_key".into(), json!({"env": "FICTIONAL_KEY"}));
    raw.insert("gemini_api_key".into(), json!(""));
    raw.insert("compatible_api_key".into(), json!({"plain": ""}));
    file.write(&raw).unwrap();
    assert_eq!(directory.api_keys_in_file().unwrap(), 0);
}

#[test]
fn typed_in_settings_an_api_key_goes_from_the_file() {
    let (directory, file, keychain) = directory(json!([bea()]));
    let mut raw = file.read().unwrap();
    raw.insert("anthropic_api_key".into(), json!(WRITTEN));
    file.write(&raw).unwrap();
    directory.set_api_key(AiProvider::Anthropic, Secret::new("sk-ant-typed".to_owned())).unwrap();
    assert_eq!(directory.api_keys_in_file().unwrap(), 0);
    assert_eq!(directory.api_keys_kept().unwrap(), [AiProvider::Anthropic]);
    assert!(!Value::Object(file.read().unwrap()).to_string().contains(WRITTEN));
    assert_eq!(keychain.find("anthropic-api-key").unwrap().unwrap().expose(), "sk-ant-typed");
}
