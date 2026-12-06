//! SMTP token logins against a scripted server, byte for byte: OAUTHBEARER preferred to XOAUTH2, the token on AUTH's
//! line, an error challenge answered so the refusal comes, and a refused token or a disabled account as `Error::Auth`.

#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::rc::Rc;

use mm_kernel::seams::Secret;
use mm_smtp::{Client, Error};

/// One turn of a scripted server.
enum Step {
    /// What the client must write next.
    Hear(&'static str),
    /// What the server says.
    Say(&'static str),
}

use Step::{Hear, Say};

#[derive(Default)]
struct Log {
    steps: VecDeque<Step>,
    /// What the client wrote that no step has heard yet.
    pending: Vec<u8>,
}

/// A server that speaks only its script: a client that reads when it should write, or writes what it shouldn't,
/// fails the test.
#[derive(Clone, Default)]
struct Script(Rc<RefCell<Log>>);

impl Script {
    fn new(steps: impl IntoIterator<Item = Step>) -> Script {
        let script = Script::default();
        script.0.borrow_mut().steps = steps.into_iter().collect();
        script
    }

    fn finished(&self) {
        let log = self.0.borrow();
        assert!(log.steps.is_empty(), "the script still had {} steps", log.steps.len());
        assert!(log.pending.is_empty(), "the client wrote {:?} unasked", String::from_utf8_lossy(&log.pending));
    }
}

impl Read for Script {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut log = self.0.borrow_mut();
        let (n, spent) = match log.steps.front_mut() {
            Some(Say(text)) => {
                let n = text.len().min(buf.len());
                buf[..n].copy_from_slice(&text.as_bytes()[..n]);
                *text = &text[n..];
                (n, text.is_empty())
            }
            None => (0, false),
            Some(Hear(expected)) => panic!("the client read while the server waited to hear {expected:?}"),
        };
        if spent {
            log.steps.pop_front();
        }
        Ok(n)
    }
}

impl Write for Script {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut log = self.0.borrow_mut();
        log.pending.extend_from_slice(buf);
        while let Some(Hear(expected)) = log.steps.front() {
            let n = expected.len();
            if log.pending.len() < n {
                break;
            }
            assert_eq!(String::from_utf8_lossy(&log.pending[..n]), *expected, "the client wrote something else");
            log.pending.drain(..n);
            log.steps.pop_front();
        }
        if !log.pending.is_empty() && !matches!(log.steps.front(), Some(Hear(_))) {
            panic!("the client wrote {:?} when the server was to speak", String::from_utf8_lossy(&log.pending));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const ADA: &str = "ada@example.test";
/// What Stalwart offers on 465, as seen live.
const EHLO: &str = "250-mail.example.test\r\n250-SIZE 52428800\r\n250 AUTH PLAIN LOGIN XOAUTH2 OAUTHBEARER\r\n";
/// `n,a=ada@example.test,^Aauth=Bearer tok-ada^A^A` in base64, OAUTHBEARER's initial response.
const OAUTHBEARER: &str = "AUTH OAUTHBEARER bixhPWFkYUBleGFtcGxlLnRlc3QsAWF1dGg9QmVhcmVyIHRvay1hZGEBAQ==\r\n";
/// `user=ada@example.test^Aauth=Bearer tok-ada^A^A` in base64, XOAUTH2's initial response.
const XOAUTH2: &str = "AUTH XOAUTH2 dXNlcj1hZGFAZXhhbXBsZS50ZXN0AWF1dGg9QmVhcmVyIHRvay1hZGEBAQ==\r\n";
/// The error challenge a server sends for a token it won't take: `{"status":"invalid_token"}` in base64.
const CHALLENGE: &str = "334 eyJzdGF0dXMiOiJpbnZhbGlkX3Rva2VuIn0=\r\n";

fn token() -> Secret {
    Secret::new("tok-ada".to_owned())
}

/// The greeting and EHLO offering `ehlo`, then `steps`.
fn offering(ehlo: &'static str, steps: impl IntoIterator<Item = Step>) -> Script {
    Script::new([Say("220 ready\r\n"), Hear("ehlo [127.0.0.1]\r\n"), Say(ehlo)].into_iter().chain(steps))
}

fn login(script: &Script, user: &str, token: &Secret) -> Result<(), Error> {
    let mut client = Client::greet(script.clone(), LOCAL).unwrap();
    client.ehlo().unwrap();
    client.login_bearer(user, token)
}

#[test]
fn oauthbearer_is_preferred_and_its_235_is_a_login() {
    let script = offering(EHLO, [Hear(OAUTHBEARER), Say("235 2.7.0 Authentication succeeded.\r\n")]);
    assert_eq!(login(&script, ADA, &token()), Ok(()));
    script.finished();
}

#[test]
fn xoauth2_is_spoken_when_it_is_the_only_token_mechanism_offered() {
    let script = offering("250-fake\r\n250 AUTH PLAIN XOAUTH2\r\n", [Hear(XOAUTH2), Say("235 ok\r\n")]);
    assert_eq!(login(&script, ADA, &token()), Ok(()));
    script.finished();

    // An old-style `AUTH=` line offers it as well.
    let script = offering("250-fake\r\n250-AUTH=XOAUTH2\r\n250 SIZE\r\n", [Hear(XOAUTH2), Say("235 ok\r\n")]);
    assert_eq!(login(&script, ADA, &token()), Ok(()));
    script.finished();
}

#[test]
fn an_error_challenge_is_answered_so_the_refusal_comes_and_only_one_mechanism_is_tried() {
    let script = offering(EHLO, [Hear(OAUTHBEARER), Say(CHALLENGE), Hear("AQ==\r\n"), Say("535 5.7.8 bad token\r\n")]);
    let e = login(&script, ADA, &token()).unwrap_err();
    script.finished();
    assert_eq!(e, Error::Auth(535));
    assert_eq!((e.said(), e.permanent(), e.unreachable()), ("auth failed", true, false));

    let script = offering(
        "250-fake\r\n250 AUTH XOAUTH2\r\n",
        [Hear(XOAUTH2), Say(CHALLENGE), Hear("\r\n"), Say("535 5.7.8 bad token\r\n")],
    );
    assert_eq!(login(&script, ADA, &token()).unwrap_err(), Error::Auth(535));
    script.finished();
}

#[test]
fn a_disabled_account_answers_550_and_is_an_auth_refusal() {
    let script = offering(EHLO, [Hear(OAUTHBEARER), Say("550 5.7.1 Your account is disabled.\r\n")]);
    let e = login(&script, ADA, &token()).unwrap_err();
    script.finished();
    assert_eq!((&e, e.said(), e.permanent()), (&Error::Auth(550), "auth failed", true));
}

#[test]
fn a_comma_or_equals_in_the_user_is_escaped_in_oauthbearers_header() {
    let script = offering(
        EHLO,
        [
            Hear("AUTH OAUTHBEARER bixhPWE9M0Q9MkNiQGV4YW1wbGUudGVzdCwBYXV0aD1CZWFyZXIgdG9rLWFkYQEB\r\n"),
            Say("235 ok\r\n"),
        ],
    );
    assert_eq!(login(&script, "a=,b@example.test", &token()), Ok(()));
    script.finished();
}

#[test]
fn no_token_mechanism_offered_fails_before_anything_is_sent() {
    for offered in ["250-fake\r\n250 AUTH PLAIN LOGIN\r\n", "250-fake\r\n250 SIZE\r\n"] {
        let script = offering(offered, []);
        let e = login(&script, ADA, &token()).unwrap_err();
        assert_eq!((&e, e.permanent()), (&Error::Failed, false));
        script.finished();
    }
}

#[test]
fn a_token_or_user_that_cannot_go_on_the_line_is_never_sent() {
    for (user, token) in [
        (ADA, ""),
        (ADA, "tok\u{1}ada"),
        (ADA, "tok ada"),
        (ADA, "t\u{f6}k"),
        ("ada@example.test\r\nquit", "tok-ada"),
        ("\u{e4}da@example.test", "tok-ada"),
    ] {
        let script = offering(EHLO, []);
        assert_eq!(login(&script, user, &Secret::new(token.to_owned())).unwrap_err(), Error::Unsendable);
        script.finished();
    }
}

#[test]
fn an_error_never_echoes_the_token() {
    let script = offering(EHLO, [Hear(OAUTHBEARER), Say("535 5.7.8 tok-ada is not a token\r\n")]);
    let e = login(&script, ADA, &token()).unwrap_err();
    for shown in [e.to_string(), format!("{e:?}")] {
        assert!(!shown.contains("tok-ada") && !shown.contains(ADA), "{shown}");
    }
}
