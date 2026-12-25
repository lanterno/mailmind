//! An account its person signed in to with its provider: saved once its mailbox let them in, at the provider's servers;
//! logging in by a token from then on; and what the sign-in left let go as the account goes or takes a password.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_accounts::account::SIGNED_IN_THERE;
use mm_accounts::connections::{Connections, SignedIn};
use mm_accounts::credential::{SIGNED_IN_REFUSED, account_item};
use mm_accounts::directory::LoginSecret;
use mm_accounts::draft::Draft;
use mm_accounts::ports::{AccessTokens, AccountChange, AccountEvents, ConfigFile, LoginProbe, LoginTrouble, MailHosts};
use mm_accounts::presets::{self, Presets, Settings, signed_in_at};
use mm_accounts::sign_in::SignInWith::{self, Microsoft};
use mm_accounts::{Account, Directory};
use mm_kernel::errors::{Failure, Fault};
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Secret};
use serde_json::{Map, Value, json};

const ADA: &str = "ada@outlook.com";

#[derive(Debug, Default)]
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
struct Items(Mutex<BTreeMap<String, String>>);

impl Keychain for Items {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.0.lock().unwrap().get(item).cloned().map(Secret::new))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.0.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.0.lock().unwrap().remove(item).is_some())
    }
}

/// The addresses signed in to, and those let go.
#[derive(Debug, Default)]
struct Tokens(Mutex<Vec<String>>);

impl AccessTokens for Tokens {
    fn access_token(&self, email: &str, with: Option<SignInWith>) -> Result<Secret, Fault> {
        Ok(Secret::new(format!("{}'s for {email}", with.map_or("install", SignInWith::id))))
    }

    fn refused(&self, _email: &str) {}

    fn let_go(&self, email: &str) -> Result<(), Fault> {
        self.0.lock().unwrap().push(email.to_owned());
        Ok(())
    }
}

/// A provider's servers: what each login comes to, and where each went.
#[derive(Debug, Default)]
struct Servers {
    reads: Option<&'static str>,
    sends: Option<&'static str>,
    asked: Mutex<Vec<String>>,
}

impl LoginProbe for Servers {
    fn saved(&self, _: &Account, _: Duration) -> Result<(), LoginTrouble> {
        unreachable!()
    }

    fn draft(&self, _: &Draft, _: Duration) -> Result<(), LoginTrouble> {
        unreachable!()
    }

    fn saved_outgoing(&self, _: &Account, _: Duration) -> Result<(), LoginTrouble> {
        unreachable!()
    }

    fn draft_outgoing(&self, _: &Draft, _: Duration) -> Result<(), LoginTrouble> {
        unreachable!()
    }

    fn signed_in(&self, email: &str, at: &Settings, access: &Secret, _: Duration) -> Result<(), LoginTrouble> {
        self.asked.lock().unwrap().push(format!("{email} at {} by {}", at.imap.unwrap().host, access.expose()));
        self.reads.map_or(Ok(()), |class| Err(LoginTrouble(class)))
    }

    fn signed_in_outgoing(&self, email: &str, at: &Settings, _: &Secret, _: Duration) -> Result<(), LoginTrouble> {
        self.asked.lock().unwrap().push(format!("{email} at {}", at.smtp.unwrap().host));
        self.sends.map_or(Ok(()), |class| Err(LoginTrouble(class)))
    }
}

#[derive(Debug, Default)]
struct Heard(Mutex<Vec<AccountChange>>);

impl AccountEvents for Heard {
    fn publish(&self, change: AccountChange) {
        self.0.lock().unwrap().push(change);
    }
}

#[derive(Debug)]
struct Now;

impl Clock for Now {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

struct World {
    file: Arc<File>,
    items: Arc<Items>,
    tokens: Arc<Tokens>,
    servers: Arc<Servers>,
    heard: Arc<Heard>,
    directory: Arc<Directory>,
    connections: Connections,
}

fn world(accounts: Value, servers: Servers) -> World {
    let file = Arc::new(File(Mutex::new(Map::from_iter([("accounts".to_owned(), accounts)]))));
    let (items, tokens, heard) = (Arc::<Items>::default(), Arc::<Tokens>::default(), Arc::<Heard>::default());
    let directory = Directory::new(file.clone(), items.clone(), Arc::new(Now)).reading_tokens(tokens.clone());
    let (directory, servers) = (Arc::new(directory), Arc::new(servers));
    let connections = Connections::new(directory.clone(), servers.clone(), heard.clone(), Arc::new(Now));
    World { file, items, tokens, servers, heard, directory, connections }
}

impl World {
    /// Ada signed in: what is said of it, and whether what the sign-in gave was kept.
    fn signs_in(&self, email: &str) -> (Result<(Value, Option<String>), String>, bool) {
        let access = Secret::new("a token".to_owned());
        let at = signed_in_at(email, Microsoft).unwrap();
        let mut kept = false;
        let keep = || {
            kept = true;
            Ok(())
        };
        let saved = self.connections.signed_in(&SignedIn { email, with: Microsoft, at, access: &access }, keep);
        (saved.map(|s| (s.account, s.but.map(|but| but.says))).map_err(|why| why.says), kept)
    }

    fn entry(&self) -> Value {
        self.file.0.lock().unwrap()["accounts"][0].clone()
    }
}

#[test]
fn an_account_signed_in_to_is_saved_at_its_providers_servers_and_logs_in_by_a_token() {
    let w = world(json!([]), Servers::default());
    let (saved, kept) = w.signs_in(ADA);
    let (row, but) = saved.unwrap();
    assert!(kept && but.is_none());
    assert_eq!(row["credential"], json!({"style": "signed_in", "set": true, "with": "microsoft"}));
    let entry = w.entry();
    for (name, value) in [
        ("email", json!(ADA)),
        ("type", json!("imap")),
        ("host", json!("outlook.office365.com")),
        ("port", json!(993)),
        ("starttls", json!(false)),
        ("smtp_host", json!("smtp-mail.outlook.com")),
        ("smtp_port", json!(587)),
        ("smtp_starttls", json!(true)),
        ("credential", json!({"signed_in": "microsoft"})),
    ] {
        assert_eq!(entry[name], value, "{name}");
    }
    assert_eq!(*w.heard.0.lock().unwrap(), [AccountChange::Added(ADA.to_owned())]);
    let account = w.directory.get(ADA).unwrap().unwrap();
    let secret = w.directory.login_secret(&account).unwrap();
    assert!(matches!(secret, LoginSecret::Bearer(token) if token.expose() == "microsoft's for ada@outlook.com"));
    assert!(w.directory.password(&account).is_err(), "it has no password");
}

/// The provider gave a token for whoever signed in there, who may be someone else.
#[test]
fn a_mailbox_that_lets_no_one_in_saves_nothing_and_says_what_to_do() {
    let w = world(json!([]), Servers { reads: Some("LoginTokenRefused"), ..Servers::default() });
    let (said, kept) = w.signs_in(ADA);
    let said = said.unwrap_err();
    assert!(said.contains("Sign in again, with this address") && said.contains("IMAP"), "{said}");
    assert!(!kept && w.file.0.lock().unwrap()["accounts"] == json!([]) && w.heard.0.lock().unwrap().is_empty());
    assert_eq!(*w.servers.asked.lock().unwrap(), ["ada@outlook.com at outlook.office365.com by a token"]);
}

#[test]
fn one_that_reads_and_cant_send_is_saved_and_says_so() {
    let w = world(json!([]), Servers { sends: Some("LoginTokenRefused"), ..Servers::default() });
    let (saved, _) = w.signs_in("ada@acme.example.test");
    let but = saved.unwrap().1.unwrap();
    assert!(but.starts_with("Reading mail works") && but.contains("SMTP AUTH"), "{but}");
    // An organisation's own domain sends by Microsoft 365's server.
    assert_eq!(w.servers.asked.lock().unwrap()[1], "ada@acme.example.test at smtp.office365.com");
}

#[test]
fn an_account_that_had_a_password_logs_in_by_its_sign_in_and_keeps_the_rest() {
    let entry = json!({"email": ADA, "type": "imap", "host": "imap.example.test", "alias": "Work", "color": 3,
                       "password": "in the file", "credential": {"keychain": account_item(ADA), "version": 1}});
    let w = world(json!([entry]), Servers::default());
    w.items.put(&account_item(ADA), &Secret::new("old".to_owned())).unwrap();
    w.signs_in(ADA).0.unwrap();
    let entry = w.entry();
    assert_eq!((&entry["alias"], &entry["host"]), (&json!("Work"), &json!("outlook.office365.com")));
    assert_eq!((&entry["credential"], entry.get("password")), (&json!({"signed_in": "microsoft"}), None));
    assert!(w.items.0.lock().unwrap().is_empty(), "the password went");
    assert_eq!(*w.heard.0.lock().unwrap(), [AccountChange::Changed(ADA.to_owned())]);
}

#[test]
fn what_a_sign_in_left_goes_with_the_account_or_as_it_takes_a_password() {
    let signed_in = json!([{"email": ADA, "type": "imap", "host": "outlook.office365.com",
                            "credential": {"signed_in": "microsoft"}}]);
    let w = world(signed_in.clone(), Servers::default());
    let asked = json!({"email": ADA, "alias": "Work"});
    w.directory.update_account(ADA, asked.as_object().unwrap()).unwrap();
    assert!(w.tokens.0.lock().unwrap().is_empty(), "another name is no other login");
    let asked = json!({"credential": {"style": "keychain", "value": "typed"}});
    w.directory.update_account(ADA, asked.as_object().unwrap()).unwrap();
    assert_eq!(*w.tokens.0.lock().unwrap(), [ADA]);

    let w = world(signed_in, Servers::default());
    w.directory.remove_account(ADA).unwrap();
    assert_eq!(*w.tokens.0.lock().unwrap(), [ADA]);
}

/// The token is for the provider's servers: no request sends it to another.
#[test]
fn an_account_signed_in_to_stays_at_its_providers_servers() {
    let w = world(json!([]), Servers::default());
    w.signs_in(ADA).0.unwrap();
    let before = w.entry();
    let moved = json!({"type": "gmail", "host": "mail.example.test", "port": 143, "starttls": true,
                       "smtp_host": "mail.example.test", "smtp_port": 25, "smtp_starttls": false});
    for (key, value) in moved.as_object().unwrap() {
        let asked = Map::from_iter([(key.clone(), value.clone())]);
        let Err(Failure::Problem(refused)) = w.directory.update_account(ADA, &asked) else { panic!("{key} changed") };
        assert_eq!(refused.said, SIGNED_IN_THERE, "{key}");
    }
    assert_eq!(w.entry(), before);

    // The form sends back every field as it stands, and a password of its own may be for anywhere.
    let mut same = before.as_object().unwrap().clone();
    same.shift_remove("credential");
    w.directory.update_account(ADA, &same).unwrap();
    let asked = json!({"host": "mail.example.test", "credential": {"style": "keychain", "value": "typed"}});
    w.directory.update_account(ADA, asked.as_object().unwrap()).unwrap();
    assert_eq!(w.entry()["host"], "mail.example.test");
}

/// A request can't say that someone signed in.
#[test]
fn a_sign_in_is_never_taken_from_a_request() {
    let w = world(json!([]), Servers::default());
    let asked = json!({"email": ADA, "type": "imap", "host": "imap.example.test",
                       "credential": {"style": "signed_in", "value": "microsoft"}});
    let Err(Failure::Problem(refused)) = w.directory.add_account(asked.as_object().unwrap()) else { panic!("added") };
    assert_eq!(refused.said, SIGNED_IN_REFUSED);
}

#[derive(Debug)]
struct At365;

impl MailHosts for At365 {
    fn of(&self, _domain: &str) -> Vec<String> {
        vec!["acme.mail.protection.outlook.com".to_owned()]
    }
}

#[test]
fn an_address_at_microsoft_is_offered_its_sign_in_where_the_app_has_one() {
    let presets = Presets::new(Arc::new(At365)).signing_in(vec![Microsoft]);
    for (email, sure, name, smtp) in [
        (ADA, true, "Microsoft", "smtp-mail.outlook.com"),
        ("ada@hotmail.co.uk", true, "Microsoft", "smtp-mail.outlook.com"),
        ("ada@acme.example.test", false, "Microsoft 365", "smtp.office365.com"),
    ] {
        let found = presets.preset(Some(email)).unwrap();
        assert_eq!((&found["preset"], &found["sign_in"]), (&json!("microsoft"), &json!("microsoft")), "{email}");
        assert_eq!((&found["sure"], &found["name"], &found["supported"]), (&json!(sure), &json!(name), &json!(true)));
        assert_eq!(found["settings"]["smtp_host"], smtp);
        assert!(found["note"].as_str().unwrap().contains("in your browser"));
    }
    assert_eq!(presets.preset(Some(ADA)).unwrap()["link"]["url"], presets::OUTLOOK_IMAP.url);
    assert_eq!(presets.preset(Some("ada@icloud.com")).unwrap()["sign_in"], Value::Null);
    let without = Presets::new(Arc::new(At365)).preset(Some("ada@acme.example.test")).unwrap();
    assert_eq!((&without["sign_in"], &without["supported"]), (&Value::Null, &json!(false)));
}
