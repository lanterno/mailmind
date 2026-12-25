//! The sign-in of an app on a person's own computer (RFC 8252): the provider's page in their browser, and its answer
//! back at a port on this machine.
//!
//! An installed app can keep no secret, so it has none: PKCE ties the code to the sign-in that asked for it, and `state`
//! tells the browser's answer from anything else that reaches the port. The port is a loopback one the system chooses,
//! open only while a sign-in is under way (`Landing`), and it reads one answer. The redirect is `http://localhost:<port>`:
//! Microsoft goes by the name and leaves the port out of what it compares, and takes no 127.0.0.1 without the app's
//! manifest edited by hand.

use std::fmt;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mm_kernel::seams::{Outside, Secret};
use mm_net::http::Endpoint;

use crate::{OAuthError, Pkce, Tokens, form, random_value, tokens};

/// A provider an installed app signs in to, and what it asks for there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Service {
    /// The page the browser is sent to.
    pub authorize: &'static str,
    pub token: &'static str,
    pub scopes: &'static str,
}

/// Microsoft's, for a personal account (Outlook.com) and an organisation's alike: IMAP and SMTP for the person who
/// signs in, and a refresh token.
pub const MICROSOFT: Service = Service {
    authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
    token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
    scopes: "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send offline_access",
};

/// This app as one provider knows it: the client id it was registered under, and where the provider is.
pub struct App {
    id: String,
    authorize: String,
    token: Endpoint,
    scopes: &'static str,
    outside: Arc<dyn Outside>,
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}

impl App {
    /// The app registered as `id` with `service`. None for an id that can't be one.
    pub fn new(id: &str, service: Service, outside: Arc<dyn Outside>) -> Option<App> {
        App::at(id, service.authorize, service.token, service.scopes, outside)
    }

    /// The same at other addresses, for a stand-in on this machine: each `https://`, or `http://` on a loopback host.
    pub fn at(id: &str, authorize: &str, token: &str, scopes: &'static str, outside: Arc<dyn Outside>) -> Option<App> {
        let reached = |url: &str| Endpoint::parse(url).filter(|endpoint| endpoint.tls || endpoint.loopback());
        let id = id.trim();
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        reached(authorize)?;
        Some(App { id: id.to_owned(), authorize: authorize.to_owned(), token: reached(token)?, scopes, outside })
    }

    /// Where to send the browser: the provider's page, asking for a code for the mailbox, `email` filled in there.
    pub fn authorize_url(&self, asked: &Asking, email: &str) -> String {
        let mut url = format!("{}?", self.authorize);
        let (redirect, challenge) = (asked.landing.redirect(), asked.pkce.challenge());
        let pairs = [
            ("response_type", "code"),
            ("client_id", self.id.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("scope", self.scopes),
            ("state", asked.state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("login_hint", email),
            // A browser may be signed in to another account of the person's: they choose, rather than it.
            ("prompt", "select_account"),
        ];
        form(&mut url, &pairs);
        url
    }

    /// The tokens for the code the browser came back with to `asked`.
    pub fn exchange(&self, asked: &Asking, code: &Secret) -> Result<Tokens, OAuthError> {
        let redirect = asked.landing.redirect();
        let pairs = [
            ("grant_type", "authorization_code"),
            ("code", code.expose()),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", asked.pkce.verifier()),
            ("client_id", self.id.as_str()),
        ];
        tokens(&*self.outside, &self.token, &pairs)
    }

    /// New tokens for a refresh token.
    pub fn refresh(&self, refresh: &Secret) -> Result<Tokens, OAuthError> {
        let pairs =
            [("grant_type", "refresh_token"), ("refresh_token", refresh.expose()), ("client_id", self.id.as_str())];
        tokens(&*self.outside, &self.token, &pairs)
    }
}

/// A sign-in under way: where its answer lands, and what tells it from any other.
#[derive(Debug)]
pub struct Asking {
    landing: Landing,
    state: String,
    pkce: Pkce,
}

impl Asking {
    pub fn begin() -> Result<Asking, OAuthError> {
        Ok(Asking { landing: Landing::open()?, state: random_value()?, pkce: Pkce::generate()? })
    }

    /// The code the browser comes back with, waited for until `until`, or until `over` says that no one waits for it any
    /// more. Whatever else reaches the port meanwhile is answered that it is nothing, and waited past.
    pub fn code(&self, until: Instant, over: impl Fn() -> bool) -> Result<Secret, NoCode> {
        self.landing.answer(&self.state, until, over)
    }
}

/// Why a sign-in in the browser came to no code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCode {
    /// The person said no on the provider's page, or closed it there.
    Declined,
    /// The provider sent the browser back with an error of another kind.
    Refused,
    /// Nobody came back in time.
    TimedOut,
    /// It was given up on here.
    Over,
}

/// The port a browser comes back to.
#[derive(Debug)]
struct Landing {
    listener: TcpListener,
    port: u16,
}

/// How long the port is left between two looks at it, and how long a browser's request may take to come.
const LOOK: Duration = Duration::from_millis(100);
const REQUEST: Duration = Duration::from_secs(5);
/// How many connections are read at once.
const MOST: usize = 16;
/// The longest request read: a code is a couple of kilobytes, and its browser's cookies for localhost may come with it.
const LONGEST: usize = 32 * 1024;

const DONE: &str = "You’re signed in. You can close this page and go back to MailMind.";
const NOT_DONE: &str = "You weren’t signed in. You can close this page and go back to MailMind.";
const NOTHING: &str = "There is nothing here.";

impl Landing {
    fn open() -> Result<Landing, OAuthError> {
        let failed = |_| OAuthError::Unreachable("NoPort");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        // So that a wait can end without a connection.
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        Ok(Landing { listener, port })
    }

    fn redirect(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    /// Each connection is read on a thread of its own: a browser opens some it may never ask anything on.
    fn answer(&self, state: &str, until: Instant, over: impl Fn() -> bool) -> Result<Secret, NoCode> {
        let (say, heard) = channel();
        let mut reading: Vec<JoinHandle<()>> = Vec::new();
        loop {
            if let Ok(came) = heard.try_recv() {
                return came;
            }
            if over() {
                return Err(NoCode::Over);
            }
            if Instant::now() >= until {
                return Err(NoCode::TimedOut);
            }
            reading.retain(|thread| !thread.is_finished());
            match self.listener.accept() {
                Ok((browser, _)) if reading.len() < MOST => {
                    let (say, state) = (say.clone(), state.to_owned());
                    let read = move || {
                        if let Some(came) = came_back(browser, &state) {
                            let _ = say.send(came);
                        }
                    };
                    reading.extend(std::thread::Builder::new().name("sign-in's answer".to_owned()).spawn(read).ok());
                }
                // One too many is let go; none, or one that went before it was taken, is looked for again.
                Ok(_) => {}
                Err(_) => std::thread::sleep(LOOK),
            }
        }
    }
}

/// What a browser's request says of the sign-in of this `state`, answered with a page that says so: None for one that
/// is about none, as a request for the page's icon is.
fn came_back(mut browser: TcpStream, state: &str) -> Option<Result<Secret, NoCode>> {
    let asked = target(&mut browser).and_then(|target| read_answer(&target, state));
    let (status, said) = match &asked {
        Some(Ok(_)) => ("200 OK", DONE),
        Some(Err(_)) => ("200 OK", NOT_DONE),
        None => ("404 Not Found", NOTHING),
    };
    let page = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>MailMind</title>\
         <body style=\"font:18px system-ui;margin:15vh auto;max-width:28em;padding:0 1em\"><p>{said}</p>"
    );
    // The code stays out of any other page's sight, and nothing on this one runs.
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    // The answer has come, whether or not its browser hears so.
    let _ = browser.write_all(answer.as_bytes());
    asked
}

/// What a request asks for, where it is a GET a browser makes: its headers read to their end, so that it isn't cut off
/// before it reads its answer.
fn target(browser: &mut TcpStream) -> Option<String> {
    browser.set_nonblocking(false).ok()?;
    browser.set_read_timeout(Some(REQUEST)).ok()?;
    browser.set_write_timeout(Some(REQUEST)).ok()?;
    let (mut read, mut chunk, until) = (Vec::new(), [0; 2048], Instant::now() + REQUEST);
    while !read.windows(4).any(|end| end == b"\r\n\r\n") {
        let n = browser.read(&mut chunk).ok()?;
        if n == 0 || read.len() + n > LONGEST || Instant::now() > until {
            return None;
        }
        read.extend_from_slice(chunk.get(..n)?);
    }
    let line = read.split(|b| *b == b'\r').next()?;
    let mut words = std::str::from_utf8(line).ok()?.split(' ');
    (words.next() == Some("GET")).then(|| words.next().map(str::to_owned))?
}

/// The answer a request's `target` holds for the sign-in of this `state`: None for one of no sign-in, or of another.
fn read_answer(target: &str, state: &str) -> Option<Result<Secret, NoCode>> {
    let (path, query) = target.split_once('?')?;
    let said = |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')).map(decoded);
    if path != "/" || said("state").flatten().as_deref() != Some(state) {
        return None;
    }
    Some(match (said("code").flatten(), said("error").flatten()) {
        (Some(code), None) if !code.is_empty() => Ok(Secret::new(code)),
        (_, Some(error)) if error == "access_denied" => Err(NoCode::Declined),
        _ => Err(NoCode::Refused),
    })
}

/// A form-encoded value as text: None for one that isn't.
fn decoded(value: &str) -> Option<String> {
    let (mut out, mut bytes) = (Vec::with_capacity(value.len()), value.bytes());
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'+' => b' ',
            b'%' => {
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                u8::try_from(digit()? * 16 + digit()?).ok()?
            }
            other => other,
        });
    }
    String::from_utf8(out).ok()
}
