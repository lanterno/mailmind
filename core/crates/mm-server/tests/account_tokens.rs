//! The tokens of an account signed in to with its provider (`AccountTokens`): what renews them kept in the keychain in
//! parts where it is long, a fresh one had as one nears its end or is refused, and a sign-in its provider ended. The
//! provider's token endpoint is a stand-in on loopback.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use mm_accounts::ports::AccessTokens;
use mm_accounts::sign_in::SignInWith::Microsoft;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped, keepable_name};
use mm_oauth::Tokens;
use mm_oauth::installed::App;
use mm_server::account_tokens::{AccountTokens, SignInApps, item_of};
use mm_server::held_tokens::SIGN_IN_NEEDED;
use mm_server::kept_in_parts::InParts;

const ADA: &str = "ada@example.test";

/// A keychain as the Mac's `security` is: a secret much past two thousand characters is cut, and so refused.
#[derive(Debug, Default)]
struct Items(Mutex<BTreeMap<String, String>>);

impl Keychain for Items {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.0.lock().unwrap().get(item).cloned().map(Secret::new))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        assert!(keepable_name(item), "{item}");
        if item.len() + secret.expose().len() * 2 > 4000 {
            return Err(KeychainProblem);
        }
        self.0.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.0.lock().unwrap().remove(item).is_some())
    }
}

#[derive(Debug, Default)]
struct Now(AtomicI64);

impl Clock for Now {
    fn now(&self) -> Moment {
        Moment::from_micros(1_796_525_469_000_000 + self.0.load(Ordering::SeqCst) * 1_000_000)
    }
}

#[derive(Debug)]
struct Loopback;

impl Outside for Loopback {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        assert_eq!(host, "127.0.0.1");
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        unreachable!()
    }
}

fn secret(text: &str) -> Secret {
    Secret::new(text.to_owned())
}

/// A provider that gives access tokens `fresh-1`, `fresh-2` and so on for the refresh token it gave last, each lasting an
/// hour, and a new refresh token with each; for any other it refuses the grant.
struct Provider {
    app: Arc<App>,
    /// The refresh token it takes next, and how many it has taken.
    takes: Arc<Mutex<(String, usize)>>,
}

impl Provider {
    fn taking(refresh: &str) -> Provider {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let takes = Arc::new(Mutex::new((refresh.to_owned(), 0)));
        let taking = takes.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (mut read, mut chunk) = (String::new(), [0; 8192]);
                while !read.contains("client_id=") {
                    let n = stream.read(&mut chunk).unwrap();
                    read.push_str(std::str::from_utf8(&chunk[..n]).unwrap());
                }
                let mut takes = taking.lock().unwrap();
                let (status, body) = if read.contains(&format!("&refresh_token={}&", takes.0)) {
                    let n = takes.1 + 1;
                    *takes = (format!("next-{n}"), n);
                    let access = format!(r#""access_token":"fresh-{n}","expires_in":3600"#);
                    (200, format!(r#"{{{access},"refresh_token":"next-{n}"}}"#))
                } else {
                    (400, r#"{"error":"invalid_grant"}"#.to_owned())
                };
                let head =
                    format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                stream.write_all((head + &body).as_bytes()).unwrap();
            }
        });
        let app = App::at("an-app", &url, &format!("{url}/token"), "", Arc::new(Loopback)).unwrap();
        Provider { app: Arc::new(app), takes }
    }

    fn tokens(&self, items: &Arc<Items>, clock: &Arc<Now>) -> AccountTokens {
        let apps = SignInApps { microsoft: Some(self.app.clone()), at: None };
        AccountTokens::new(items.clone(), clock.clone(), apps)
    }

    fn renewed(&self) -> usize {
        self.takes.lock().unwrap().1
    }
}

fn given(refresh: &str) -> Tokens {
    Tokens { access: secret("first"), refresh: Some(secret(refresh)), id_token: None, expires_in: Some(3600) }
}

fn token(tokens: &AccountTokens) -> String {
    tokens.access_token(ADA, Some(Microsoft)).unwrap().expose().to_owned()
}

#[test]
fn a_long_secret_is_kept_in_parts_and_read_whole() {
    let items = Arc::new(Items::default());
    let kept = InParts(items.clone());
    let of = |n: usize| "0123456789abcdef".chars().cycle().take(n).collect::<String>();
    for length in [1, 1500, 1501, 4000, 300, 9000] {
        kept.put("one", &secret(&of(length))).unwrap();
        assert_eq!(kept.find("one").unwrap().unwrap().expose(), of(length), "{length}");
        assert_eq!(items.0.lock().unwrap().len(), length.div_ceil(1500), "no part of the one before is left: {length}");
    }
    assert_eq!((kept.delete("one"), kept.delete("one")), (Ok(true), Ok(false)));
    assert!(items.0.lock().unwrap().is_empty());
    assert!(kept.find("one").unwrap().is_none());
    assert!(kept.put("one", &secret("")).is_err() && kept.put("one", &secret("two\nlines")).is_err());
}

/// A keep cut short between its parts: those of two secrets are never read as one.
#[test]
fn parts_of_two_keeps_are_no_secret() {
    let items = Arc::new(Items::default());
    let kept = InParts(items.clone());
    kept.put("one", &secret(&"a".repeat(4000))).unwrap();
    let before = items.0.lock().unwrap().clone();
    kept.put("one", &secret(&"b".repeat(4000))).unwrap();
    items.0.lock().unwrap().insert("one".to_owned(), before["one"].clone());
    assert!(kept.find("one").unwrap().is_none());
    items.0.lock().unwrap().remove("one=part2");
    assert!(kept.find("one").unwrap().is_none());
}

#[test]
fn a_token_is_renewed_as_it_nears_its_end_or_is_refused_and_after_a_restart() {
    let long = "r".repeat(3000);
    let (provider, items, clock) = (Provider::taking(&long), Arc::<Items>::default(), Arc::<Now>::default());
    let tokens = provider.tokens(&items, &clock);
    tokens.signed_in(ADA, given(&long)).unwrap();
    assert_eq!((token(&tokens), provider.renewed()), ("first".to_owned(), 0));
    clock.0.store(3400, Ordering::SeqCst);
    assert_eq!((token(&tokens), token(&tokens)), ("fresh-1".to_owned(), "fresh-1".to_owned()));
    tokens.refused(ADA);
    assert_eq!(token(&tokens), "fresh-2");
    // What renews it is in the keychain, so the next start goes on from there.
    assert_eq!(token(&provider.tokens(&items, &clock)), "fresh-3");
}

#[test]
fn a_sign_in_its_provider_ended_needs_another_and_asks_no_more_meanwhile() {
    let (provider, items, clock) = (Provider::taking("another"), Arc::<Items>::default(), Arc::<Now>::default());
    let tokens = provider.tokens(&items, &clock);
    tokens.signed_in(ADA, given("ended")).unwrap();
    tokens.refused(ADA);
    for _ in 0..2 {
        assert_eq!(tokens.access_token(ADA, Some(Microsoft)).unwrap_err(), SIGN_IN_NEEDED);
    }
    assert!(items.0.lock().unwrap().is_empty(), "nothing is kept that is no good");
    tokens.signed_in(ADA, given("another")).unwrap();
    assert_eq!(token(&tokens), "first");
}

#[test]
fn an_account_let_go_leaves_nothing_and_no_other_is_touched() {
    let (provider, items, clock) = (Provider::taking("one"), Arc::<Items>::default(), Arc::<Now>::default());
    let tokens = provider.tokens(&items, &clock);
    tokens.signed_in(ADA, given("one")).unwrap();
    tokens.signed_in("bea@example.test", given("two")).unwrap();
    tokens.let_go(ADA).unwrap();
    assert_eq!(items.0.lock().unwrap().keys().collect::<Vec<_>>(), [&item_of("bea@example.test")]);
    assert_eq!(tokens.access_token(ADA, Some(Microsoft)).unwrap_err(), SIGN_IN_NEEDED);
    // One an app that isn't registered with the provider can't renew, nor a webmail's own.
    let none = AccountTokens::new(items, clock, SignInApps::default());
    assert!(none.access_token("bea@example.test", Some(Microsoft)).is_err());
    assert!(tokens.access_token("bea@example.test", None).is_err());
}
