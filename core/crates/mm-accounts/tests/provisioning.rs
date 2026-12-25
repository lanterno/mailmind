//! The install's own mailbox (#99): the session credential, provisioning at the install's ports, and a webmail person
//! kept to that mailbox alone.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_accounts::connections::{SIGN_IN_NEEDED, quiet};
use mm_accounts::credential::{CredentialRef, Style, credential_from};
use mm_accounts::directory::{InstallMail, LoginSecret, Pin, Provisioned};
use mm_accounts::login_words::{Whose, said_for};
use mm_accounts::ports::{AccessTokens, AccountChange, AccountEvents, ConfigFile, LoginTrouble};
use mm_accounts::sign_in::SignInWith;
use mm_accounts::{Directory, tls_pin};
use mm_kernel::ai_provider::AiProvider;
use mm_kernel::errors::{Failure, Fault};
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Secret};
use serde_json::{Map, Value, json};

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

/// A Keychain that holds what it is given, and says what it let go of.
#[derive(Debug, Default)]
struct Held {
    items: Mutex<HashMap<String, String>>,
    deleted: Mutex<Vec<String>>,
}

impl Keychain for Held {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.items.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.items.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        self.deleted.lock().unwrap().push(item.to_owned());
        Ok(self.items.lock().unwrap().remove(item).is_some())
    }
}

#[derive(Debug)]
struct At(Moment);

impl Clock for At {
    fn now(&self) -> Moment {
        self.0
    }
}

#[derive(Debug, Default)]
struct Heard(Mutex<Vec<AccountChange>>);

impl AccountEvents for Heard {
    fn publish(&self, change: AccountChange) {
        self.0.lock().unwrap().push(change);
    }
}

/// A sign-in's tokens: one per address, and the addresses whose token a server refused.
#[derive(Debug, Default)]
struct Tokens {
    refused: Mutex<Vec<String>>,
}

impl AccessTokens for Tokens {
    fn access_token(&self, email: &str, with: Option<SignInWith>) -> Result<Secret, Fault> {
        assert_eq!(with, None, "the install's own");
        if email == "gone@example.test" {
            return Err(Fault::new("SignInNeeded"));
        }
        Ok(Secret::new(format!("token-for-{email}")))
    }

    fn refused(&self, email: &str) {
        self.refused.lock().unwrap().push(email.to_owned());
    }

    fn let_go(&self, _email: &str) -> Result<(), Fault> {
        panic!("the install's mailbox goes with its person")
    }
}

struct World {
    directory: Directory,
    file: Arc<File>,
    keychain: Arc<Held>,
    heard: Heard,
}

fn world(accounts: Value) -> World {
    let Value::Object(raw) = json!({"accounts": accounts}) else { unreachable!() };
    let file = Arc::new(File(Mutex::new(raw)));
    let keychain = Arc::new(Held::default());
    let clock = At(Moment::from_micros(1_793_620_800_000_000));
    let directory = Directory::new(file.clone(), keychain.clone(), Arc::new(clock));
    World { directory, file, keychain, heard: Heard::default() }
}

fn mail() -> InstallMail {
    InstallMail { host: "mail.example.test".to_owned(), imap_port: 993, smtp_port: 465 }
}

fn entries(file: &File) -> Vec<Value> {
    file.0.lock().unwrap().get("accounts").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn asked(value: Value) -> Map<String, Value> {
    let Value::Object(asked) = value else { unreachable!() };
    asked
}

fn refused(failure: Failure) -> String {
    match failure {
        Failure::Problem(problem) => problem.said,
        Failure::Fault(fault) => panic!("a fault, not a refusal: {}", fault.class),
    }
}

fn provisioned(world: &World) {
    let done = world.directory.provision("ada@example.test", &mail(), &world.heard).unwrap();
    assert_eq!(done, Provisioned::Added);
}

#[test]
fn a_session_credential_parses_and_shows_only_that_it_is_set() {
    let named = CredentialRef::parse(Some(&json!({"session": "install"})));
    assert_eq!(named.style, Some(Style::Session));
    assert_eq!(named.masked(), json!({"style": "session", "set": true}));
    assert!(!named.holds_secret());
    assert_eq!(format!("{named:?}"), "CredentialRef { style: Some(Session), .. }");
    // Only the install's sign-in is one.
    let other = CredentialRef::parse(Some(&json!({"session": "elsewhere"})));
    assert_eq!(other.style, Some(Style::Unknown));
}

#[test]
fn a_request_cannot_write_a_session_credential() {
    let asked = json!({"style": "session", "value": "x"});
    let said = credential_from(Some(&asked)).unwrap_err();
    assert_eq!(said.said, mm_accounts::credential::SESSION_REFUSED);

    let world = world(json!([]));
    let add = asked_add("bea@example.test", json!({"style": "session"}));
    assert_eq!(refused(world.directory.add_account(&add).unwrap_err()), mm_accounts::credential::SESSION_REFUSED);
    assert!(entries(&world.file).is_empty());
}

fn asked_add(email: &str, credential: Value) -> Map<String, Value> {
    asked(json!({"email": email, "type": "imap", "host": "imap.example.test", "credential": credential}))
}

#[test]
fn provisioning_writes_the_install_mailbox_at_the_ports_it_is_given() {
    let world = world(json!([]));
    let mail = InstallMail { host: " mail.example.test ".to_owned(), imap_port: 10993, smtp_port: 10465 };
    let done = world.directory.provision(" ada@example.test ", &mail, &world.heard).unwrap();
    assert_eq!(done, Provisioned::Added);
    let written = entries(&world.file);
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0],
        json!({"email": "ada@example.test", "type": "install", "host": "mail.example.test", "port": 10993,
               "starttls": false, "smtp_host": "mail.example.test", "smtp_port": 10465, "smtp_starttls": false,
               "credential": {"session": "install"}, "provisioned": true, "colour": 0})
    );
    assert_eq!(*world.heard.0.lock().unwrap(), vec![AccountChange::Added("ada@example.test".to_owned())]);

    let account = world.directory.get("ada@example.test").unwrap().unwrap();
    assert_eq!(account.kind, "install");
    assert_eq!(account.imap_server(), Some(("mail.example.test".to_owned(), 10993)));
    assert!(!account.starttls);
    let row = &world.directory.listed().unwrap()["accounts"][0];
    assert_eq!(row["credential"], json!({"style": "session", "set": true}));
    assert_eq!((row["smtp_port"].clone(), row["smtp_starttls"].clone()), (json!(10465), json!(false)));
}

#[test]
fn provisioning_again_writes_nothing_and_says_nothing() {
    let world = world(json!([]));
    provisioned(&world);
    let before = entries(&world.file);
    for _ in 0..3 {
        assert_eq!(world.directory.provision("ADA@example.test", &mail(), &world.heard).unwrap(), Provisioned::Kept);
    }
    assert_eq!(entries(&world.file), before);
    assert_eq!(world.heard.0.lock().unwrap().len(), 1);
}

#[test]
fn provisioning_follows_the_install_when_its_ports_move() {
    let world = world(json!([]));
    provisioned(&world);
    let moved = InstallMail { smtp_port: 587, ..mail() };
    assert_eq!(world.directory.provision("ada@example.test", &moved, &world.heard).unwrap(), Provisioned::Changed);
    assert_eq!(entries(&world.file)[0]["smtp_port"], json!(587));
    assert_eq!(world.heard.0.lock().unwrap().last(), Some(&AccountChange::Changed("ada@example.test".to_owned())));
}

#[test]
fn the_installs_mailbox_pins_no_certificate_as_stalwart_makes_itself_a_new_one_at_each_start() {
    let world = world(json!([]));
    provisioned(&world);
    let endpoint = tls_pin::endpoint("127.0.0.1", 993);
    let first = tls_pin::fingerprint(b"the certificate Stalwart made at its first start");
    let next = tls_pin::fingerprint(b"the one it made at its next");
    assert_eq!(world.directory.tls_pin("ada@example.test", &endpoint, &first).unwrap(), Pin::Install);
    assert_eq!(world.directory.tls_pin("ada@example.test", &endpoint, &next).unwrap(), Pin::Install);
    assert_eq!(entries(&world.file)[0].get("tls_pins"), None, "nothing is written");

    // A pin an older version kept for it is held to no more.
    world.file.0.lock().unwrap()["accounts"][0]["tls_pins"] = json!({endpoint.clone(): first});
    assert_eq!(world.directory.tls_pin("ada@example.test", &endpoint, &next).unwrap(), Pin::Install);

    // An account added by hand at a loopback server is still pinned on first use.
    let world = self::world(json!([{"email": "bea@example.test", "type": "imap", "host": "127.0.0.1", "port": 1143}]));
    assert_eq!(world.directory.tls_pin("bea@example.test", &endpoint, &first).unwrap(), Pin::Kept);
    assert_eq!(world.directory.tls_pin("bea@example.test", &endpoint, &next).unwrap(), Pin::Other);
}

#[test]
fn a_trash_its_person_named_stands_when_the_installs_ports_move() {
    let world = world(json!([]));
    provisioned(&world);
    let edit = asked(json!({"email": "ada@example.test", "trash": "Deleted Items"}));
    world.directory.update_account("ada@example.test", &edit).unwrap();
    let moved = InstallMail { imap_port: 1993, ..mail() };
    assert_eq!(world.directory.provision("ada@example.test", &moved, &world.heard).unwrap(), Provisioned::Changed);
    assert_eq!(entries(&world.file)[0]["port"], json!(1993));
    assert_eq!(world.directory.get("ada@example.test").unwrap().unwrap().trash, "Deleted Items");
}

#[test]
fn provisioning_takes_over_an_entry_added_by_hand_and_lets_its_password_go() {
    let world = world(json!([{"email": "ada@example.test", "type": "imap", "host": "imap.example.test",
                              "trash": "Trash", "tls_pins": {"imap.example.test:993": "ab"},
                              "credential": {"keychain": "account:ada@example.test", "version": 1}}]));
    world.keychain.items.lock().unwrap().insert("account:ada@example.test".to_owned(), "app-password-0".to_owned());
    let done = world.directory.provision("ada@example.test", &mail(), &world.heard).unwrap();
    assert_eq!(done, Provisioned::Changed);
    let entry = &entries(&world.file)[0];
    assert_eq!(entry["credential"], json!({"session": "install"}));
    assert_eq!((entry.get("trash"), entry.get("tls_pins")), (None, None));
    assert_eq!(*world.keychain.deleted.lock().unwrap(), vec!["account:ada@example.test".to_owned()]);
}

#[test]
fn provisioning_refuses_what_names_no_mailbox_or_server() {
    let world = world(json!([]));
    let no_port = InstallMail { imap_port: 0, ..mail() };
    let no_host = InstallMail { host: "mail example.test".to_owned(), ..mail() };
    assert!(world.directory.provision("ada", &mail(), &world.heard).is_err());
    assert!(world.directory.provision("ada@example.test", &no_port, &world.heard).is_err());
    assert!(world.directory.provision("ada@example.test", &no_host, &world.heard).is_err());
    assert!(entries(&world.file).is_empty());
    assert!(world.heard.0.lock().unwrap().is_empty());
}

#[test]
fn a_provisioned_mailbox_keeps_its_server_and_sign_in() {
    let world = world(json!([]));
    provisioned(&world);
    let before = entries(&world.file);
    for change in [
        json!({"host": "elsewhere.example.test"}),
        json!({"port": 143}),
        json!({"starttls": true}),
        json!({"smtp_host": "elsewhere.example.test"}),
        json!({"smtp_port": "587"}),
        json!({"smtp_starttls": true}),
        json!({"type": "imap"}),
        json!({"credential": {"style": "keychain", "value": "a password"}}),
        json!({"credential": {"style": "env", "var": "MAIL_PASSWORD"}}),
        json!({"credential": {"style": "session"}}),
    ] {
        let mut asked = asked(change.clone());
        asked.insert("email".into(), json!("ada@example.test"));
        let said = world.directory.update_account("ada@example.test", &asked).unwrap_err();
        assert_eq!(refused(said), mm_accounts::account::PROVISIONED_REFUSED, "{change}");
    }
    assert_eq!(entries(&world.file), before);
    assert!(world.keychain.items.lock().unwrap().is_empty());

    let said = world.directory.remove_account("ada@example.test").unwrap_err();
    assert_eq!(refused(said), mm_accounts::directory::PROVISIONED_KEPT);
    assert_eq!(entries(&world.file), before);
}

#[test]
fn a_provisioned_mailbox_takes_its_alias_and_a_form_sent_back_whole() {
    let world = world(json!([]));
    provisioned(&world);
    let row = world.directory.listed().unwrap()["accounts"][0].clone();
    let mut asked = asked(row);
    // A form sends its fields back, never the masked credential, which no account's edit takes.
    asked.shift_remove("credential");
    asked.insert("alias".into(), json!("Ada at work"));
    asked.insert("port".into(), json!("993"));
    let row = world.directory.update_account("ada@example.test", &asked).unwrap().unwrap();
    assert_eq!(row["alias"], json!("Ada at work"));
    assert_eq!(row["credential"], json!({"style": "session", "set": true}));
    assert_eq!(entries(&world.file)[0]["provisioned"], json!(true));
}

#[test]
fn no_account_is_made_the_install_mailbox_by_hand() {
    let world = world(json!([{"email": "bea@example.test", "type": "imap", "host": "imap.example.test",
                              "credential": {"env": "BEA_PASSWORD"}}]));
    let mut add = asked_add("cy@example.test", json!({"style": "env", "var": "CY_PASSWORD"}));
    add.insert("type".into(), json!("install"));
    assert_eq!(refused(world.directory.add_account(&add).unwrap_err()), mm_accounts::account::INSTALL_REFUSED);
    let edit = asked(json!({"email": "bea@example.test", "type": "install"}));
    let said = world.directory.update_account("bea@example.test", &edit).unwrap_err();
    assert_eq!(refused(said), mm_accounts::account::INSTALL_REFUSED);
    assert_eq!(entries(&world.file)[0]["type"], json!("imap"));
}

#[test]
fn a_webmail_person_adds_no_other_account() {
    let world = world(json!([]));
    let World { directory, file, heard, .. } = world;
    let directory = directory.provisioned_only();
    let add = asked_add("bea@example.test", json!({"style": "env", "var": "BEA_PASSWORD"}));
    assert_eq!(refused(directory.add_account(&add).unwrap_err()), mm_accounts::directory::ONLY_PROVISIONED);
    assert!(entries(&file).is_empty());
    // Their own mailbox is provisioned all the same.
    assert_eq!(directory.provision("ada@example.test", &mail(), &heard).unwrap(), Provisioned::Added);
    assert_eq!(entries(&file).len(), 1);
}

#[test]
fn a_desktop_directory_still_adds_accounts() {
    let world = world(json!([]));
    let add = asked_add("bea@example.test", json!({"style": "env", "var": "BEA_PASSWORD"}));
    assert_eq!(world.directory.add_account(&add).unwrap()["email"], json!("bea@example.test"));
}

#[test]
fn a_session_login_is_a_bearer_token_from_the_sign_in() {
    let world = world(json!([]));
    provisioned(&world);
    let account = world.directory.get("ada@example.test").unwrap().unwrap();

    // With no sign-in's tokens given, there is nothing to log in with yet; and never a password.
    assert_eq!(world.directory.login_secret(&account).unwrap_err(), Fault::new("CredentialNotReadHere"));
    assert_eq!(world.directory.password(&account).unwrap_err(), Fault::new("CredentialNotReadHere"));

    let tokens = Arc::new(Tokens::default());
    let directory = world.directory.reading_tokens(tokens.clone());
    match directory.login_secret(&account).unwrap() {
        LoginSecret::Bearer(token) => assert_eq!(token.expose(), "token-for-ada@example.test"),
        LoginSecret::Password(_) => panic!("a session logs in with a token"),
    }
    let gone = mm_accounts::Account { email: "gone@example.test".to_owned(), ..account };
    assert_eq!(directory.login_secret(&gone).unwrap_err(), Fault::new("SignInNeeded"));
    assert!(tokens.refused.lock().unwrap().is_empty());
}

#[test]
fn a_password_account_still_logs_in_with_its_password() {
    let world = world(json!([{"email": "bea@example.test", "type": "imap", "host": "imap.example.test",
                              "credential": {"keychain": "account:bea@example.test"}}]));
    world.keychain.items.lock().unwrap().insert("account:bea@example.test".to_owned(), "app-password-0".to_owned());
    let directory = world.directory.reading_tokens(Arc::new(Tokens::default()));
    let account = directory.get("bea@example.test").unwrap().unwrap();
    match directory.login_secret(&account).unwrap() {
        LoginSecret::Password(password) => assert_eq!(password.expose(), "app-password-0"),
        LoginSecret::Bearer(_) => panic!("a password account logs in with its password"),
    }
}

#[test]
fn the_install_mailbox_assumes_no_trash_folder() {
    // Its Trash is the folder the server's LIST marks \Trash (SPECIAL-USE: Stalwart's "Deleted Items"), as the
    // Mailbox finds it for a name no folder has: none is named here.
    let world = world(json!([]));
    provisioned(&world);
    let account = world.directory.get("ada@example.test").unwrap().unwrap();
    assert_eq!(account.trash, "");
    assert_eq!(world.directory.listed().unwrap()["accounts"][0]["trash"], json!(""));
    // A Trash a person names for it stands, as any account's does.
    let edit = asked(json!({"email": "ada@example.test", "trash": "Deleted Items"}));
    world.directory.update_account("ada@example.test", &edit).unwrap();
    assert_eq!(world.directory.get("ada@example.test").unwrap().unwrap().trash, "Deleted Items");
}

#[test]
fn a_sign_in_that_ended_says_to_sign_in_again() {
    for class in ["SignInNeeded", "LoginTokenRefused"] {
        let error = quiet(LoginTrouble(class));
        assert_eq!(error, SIGN_IN_NEEDED);
        let said = said_for(LoginTrouble(class), error, Whose { kind: Some("install"), ..Whose::default() }, false);
        assert!(said.says.contains("Sign in again"), "{}", said.says);
        assert_eq!(said.link, None);
    }
}

#[test]
fn a_webmail_person_meets_their_mailbox_and_their_sign_in_alone() {
    let World { directory, .. } = world(json!([]));
    assert!(directory.adds_accounts() && directory.keeps_bridge_password() && directory.keeps_api_keys());
    assert_eq!(directory.credential_styles(), ["keychain", "op", "env", "proton_bridge"]);
    assert!(directory.account_types().starts_with(&["gmail", "imap", "proton"]));
    let directory = directory.provisioned_only().keys_from_install();
    assert!(!directory.adds_accounts() && !directory.keeps_bridge_password() && !directory.keeps_api_keys());
    assert_eq!(directory.account_types(), ["install"]);
    assert_eq!(directory.credential_styles(), ["session"]);
}

#[test]
fn a_webmail_person_chooses_no_credential_for_an_account_written_by_hand() {
    let world = world(json!([{"email": "bea@example.test", "type": "imap", "host": "imap.example.test",
                              "credential": {"keychain": "mailmind-bea@example.test", "version": 1}}]));
    let World { directory, file, keychain, .. } = world;
    let directory = directory.provisioned_only();
    let styles = [
        json!({"style": "op", "ref": "op://x/y/z"}),
        json!({"style": "env", "var": "BEA"}),
        json!({"style": "proton_bridge"}),
        json!({"style": "keychain", "value": "pw-0000"}),
    ];
    for credential in styles {
        let edit = asked(json!({"email": "bea@example.test", "credential": credential}));
        let said = directory.update_account("bea@example.test", &edit).unwrap_err();
        assert_eq!(refused(said), mm_accounts::directory::STYLE_NOT_HERE);
    }
    assert_eq!(entries(&file)[0]["credential"]["keychain"], json!("mailmind-bea@example.test"));
    assert!(keychain.items.lock().unwrap().is_empty());
    // Its alias is theirs to change.
    let edit = asked(json!({"email": "bea@example.test", "alias": "Bea"}));
    assert_eq!(directory.update_account("bea@example.test", &edit).unwrap().unwrap()["alias"], json!("Bea"));
}

#[test]
fn a_webmail_person_keeps_no_bridge_password_and_no_ai_key() {
    let World { directory, file, keychain, .. } = world(json!([]));
    let directory = directory.provisioned_only().keys_from_install();
    let said = directory.set_bridge_password(Secret::new("pw-0000".into())).unwrap_err();
    assert_eq!(refused(said), mm_accounts::directory::NO_BRIDGE);
    assert_eq!(refused(directory.clear_bridge_password().unwrap_err()), mm_accounts::directory::NO_BRIDGE);
    let said = directory.set_api_key(AiProvider::Anthropic, Secret::new("sk-ant-test-0000".into())).unwrap_err();
    assert_eq!(refused(said), mm_accounts::directory::INSTALL_KEYS);
    let said = directory.clear_api_key(AiProvider::Anthropic).unwrap_err();
    assert_eq!(refused(said), mm_accounts::directory::INSTALL_KEYS);
    assert!(keychain.items.lock().unwrap().is_empty() && keychain.deleted.lock().unwrap().is_empty());
    assert_eq!(file.0.lock().unwrap().len(), 1, "the file holds its accounts alone");
}
