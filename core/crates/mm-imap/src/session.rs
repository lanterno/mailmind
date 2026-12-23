//! A connection to an account's IMAP server: TLS, then a login, then the commands the Mailbox sends.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::Fault;
use mm_kernel::seams::{Outside, Secret};
use mm_mailbox::ports::{MailSession, SessionError};
use mm_mailbox::roles::Folder;
use mm_mailbox::session::ServerError;
use mm_net::{Line, Lines};

use crate::codec::{self, Said};
use crate::list::{self, head_and_literal, strip_prefix_ignoring_case};
use crate::sasl::{self, Bearer};
use crate::wire::{Piece, Stream, Wire};

/// Where a server listens and how TLS starts there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    /// STARTTLS on a plain connection, as Proton Bridge has it; else TLS from the first byte.
    pub starttls: bool,
    /// The server is on this machine, so its certificate is pinned by the caller rather than verified.
    pub loopback: bool,
}

/// Why a connection or a command didn't go, by its class alone: never what a server said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server couldn't be reached, the connection was lost, TLS failed or the login was refused: asking again
    /// later may help.
    Unreachable(&'static str),
    /// The server refused a command, or a value couldn't be sent: asking again won't help.
    Refused(&'static str),
}

impl From<Error> for ServerError {
    fn from(error: Error) -> ServerError {
        match error {
            Error::Unreachable(class) => ServerError::Unreachable(class),
            Error::Refused(class) => ServerError::Refused(class),
        }
    }
}

impl From<Error> for SessionError {
    fn from(error: Error) -> SessionError {
        match error {
            Error::Unreachable(class) => SessionError::Unreachable(class),
            Error::Refused(class) => SessionError::Failed(Fault::new(class)),
        }
    }
}

impl From<mm_net::Lost> for Error {
    fn from(lost: mm_net::Lost) -> Error {
        Error::Unreachable(lost.0)
    }
}

fn lost(e: &io::Error) -> Error {
    mm_net::lost(e).into()
}

/// A command's untagged responses, and the status of its tagged one (`OK`, `NO` or `BAD`) with the rest of its line.
pub(crate) struct Answer {
    pub(crate) untagged: Vec<Vec<Piece>>,
    pub(crate) status: String,
    text: String,
    /// The tagged line, as it came.
    pub(crate) tagged: String,
}

impl Answer {
    pub(crate) fn new(untagged: Vec<Vec<Piece>>, status: String, text: String, tagged: String) -> Answer {
        Answer { untagged, status, text, tagged }
    }

    /// What each untagged response said, and then what the tagged one's code said, as imap-proto reads them.
    pub(crate) fn said(&self) -> Vec<Said> {
        let mut out: Vec<Said> = self.untagged.iter().map(|r| codec::read(&codec::raw(r))).collect();
        out.push(codec::read(format!("{}\r\n", self.tagged).as_bytes()));
        out
    }

    /// Whether the tagged response's text begins with the response code `code` (`[NONEXISTENT] ...`), in any case.
    pub(crate) fn coded(&self, code: &str) -> bool {
        self.text.strip_prefix('[').is_some_and(|text| {
            let said = text.split([']', ' ']).next().unwrap_or_default();
            said.eq_ignore_ascii_case(code)
        })
    }

    /// The server did it, or a refusal of `class`.
    pub(crate) fn done(self, class: &'static str) -> Result<Answer, Error> {
        if self.status == "OK" { Ok(self) } else { Err(Error::Refused(class)) }
    }
}

#[derive(Debug)]
pub(crate) struct Connection {
    pub(crate) wire: Wire,
    sent: u32,
    pub(crate) capabilities: Vec<String>,
    /// Held for a stop that ends it from another thread.
    line: Line,
}

impl Connection {
    pub(crate) fn new(stream: Stream, line: Line) -> Connection {
        Connection { wire: Wire::new(stream), sent: 0, capabilities: Vec::new(), line }
    }

    /// Why it was lost. One that a stop ended had heard nothing, as one that waited its whole time.
    fn lost(&self, e: &io::Error) -> Error {
        if self.line.was_cut() { Error::Unreachable("Timeout") } else { lost(e) }
    }

    /// The tag of the next command sent.
    pub(crate) fn next_tag(&mut self) -> String {
        self.sent += 1;
        format!("MM{}", self.sent)
    }

    pub(crate) fn command(&mut self, command: &[u8]) -> Result<Answer, Error> {
        self.exchange(command, None)
    }

    /// Send `command`, with `literal` after it as a literal once the server asks for it (`+`); then read to the tagged
    /// answer. A server that refuses the literal answers before asking, and it is never sent.
    pub(crate) fn exchange(&mut self, command: &[u8], literal: Option<&[u8]>) -> Result<Answer, Error> {
        let tag = self.next_tag();
        let mut line = Vec::with_capacity(tag.len() + 1 + command.len() + 16);
        line.extend_from_slice(tag.as_bytes());
        line.push(b' ');
        line.extend_from_slice(command);
        if let Some(literal) = literal {
            line.extend_from_slice(format!(" {{{}}}", literal.len()).as_bytes());
        }
        let sent = self.wire.send(&line);
        line.fill(0);
        sent.map_err(|e| self.lost(&e))?;
        let mut untagged = Vec::new();
        let mut waiting = literal;
        loop {
            let response = self.wire.response().map_err(|e| self.lost(&e))?;
            let Some(Piece::Text(first)) = response.first() else {
                return Err(Error::Unreachable("ProtocolError"));
            };
            if let Some(rest) = first.strip_prefix(&tag).and_then(|r| r.strip_prefix(' ')) {
                let (status, text) = rest.split_once(' ').unwrap_or((rest, ""));
                return Ok(Answer::new(untagged, status.to_ascii_uppercase(), text.to_owned(), first.clone()));
            }
            if first.starts_with('+') {
                match waiting.take() {
                    Some(bytes) => self.wire.send(bytes).map_err(|e| self.lost(&e))?,
                    None => return Err(Error::Unreachable("ProtocolError")),
                }
                continue;
            }
            if strip_prefix_ignoring_case(first, "* BYE").is_some() {
                return Err(Error::Unreachable("Abort"));
            }
            untagged.push(response);
        }
    }

    fn learn_capabilities(&mut self, said: &str) -> Result<(), Error> {
        if let Some(found) = capability_code(said) {
            self.capabilities = found;
            return Ok(());
        }
        let answer = self.command(b"CAPABILITY")?;
        for response in &answer.untagged {
            if let Some(Piece::Text(first)) = response.first()
                && let Some(rest) = strip_prefix_ignoring_case(first, "* CAPABILITY ")
            {
                self.capabilities = rest.split_whitespace().map(str::to_ascii_uppercase).collect();
            }
        }
        Ok(())
    }
}

/// `[CAPABILITY ...]` in a server's line, as the capabilities it lists.
fn capability_code(said: &str) -> Option<Vec<String>> {
    let upper = said.to_ascii_uppercase();
    let start = upper.find("[CAPABILITY ")? + "[CAPABILITY ".len();
    let end = upper[start..].find(']')? + start;
    Some(upper[start..end].split_whitespace().map(str::to_owned).collect())
}

/// A server connected over TLS, its certificate in hand, and not logged in yet.
#[derive(Debug)]
pub struct Server {
    pub(crate) connection: Connection,
    certificate: Vec<u8>,
}

impl Server {
    /// Connect to `endpoint` through `outside` and start TLS, the connection held in `lines`. Nothing that names the
    /// account is sent.
    pub fn connect(
        outside: &dyn Outside,
        endpoint: Endpoint<'_>,
        timeout: Duration,
        lines: &Arc<Lines>,
    ) -> Result<Server, Error> {
        outside.reach(endpoint.host).map_err(|_| Error::Unreachable("Tripped"))?;
        let config = mm_net::tls::config(endpoint.loopback)?;
        let (tcp, line) = lines.connect(endpoint.host, endpoint.port, timeout)?;
        let name = mm_net::server_name(endpoint.host)?;
        let starttls = endpoint.starttls;
        let stream = if starttls { Stream::Plain(tcp) } else { mm_net::handshake(config.clone(), name.clone(), tcp)? };
        let mut connection = Connection::new(stream, line);
        let greeting = connection.wire.response().map_err(|e| lost(&e))?;
        let Some(Piece::Text(greeting)) = greeting.first() else {
            return Err(Error::Unreachable("ProtocolError"));
        };
        if strip_prefix_ignoring_case(greeting, "* OK").is_none()
            && strip_prefix_ignoring_case(greeting, "* PREAUTH").is_none()
        {
            return Err(Error::Unreachable("Abort"));
        }
        let greeting = greeting.clone();
        connection.learn_capabilities(&greeting)?;
        if starttls {
            if !connection.capabilities.iter().any(|c| c == "STARTTLS") {
                return Err(Error::Unreachable("Abort"));
            }
            let answer = connection.command(b"STARTTLS")?;
            if answer.status != "OK" || connection.wire.holds_unread() {
                return Err(Error::Unreachable("TlsError"));
            }
            let Connection { wire, sent, capabilities, line } = connection;
            let Stream::Plain(tcp) = wire.stream else {
                return Err(Error::Unreachable("TlsError"));
            };
            let tls = mm_net::handshake(config, name, tcp)?;
            connection = Connection { wire: Wire::new(tls), sent, capabilities, line };
            connection.learn_capabilities("")?;
        }
        let certificate = connection.wire.stream.peer_certificate().ok_or(Error::Unreachable("NoCertificate"))?;
        Ok(Server { connection, certificate })
    }

    /// The DER bytes of the certificate the server presented, for its pin to be checked before `login`.
    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    /// Log in. A login that didn't work is unreachable: `LoginRefused` when the server said no, or one of Gmail's own
    /// refusals (`login_failed`), `LoginUnavailable` when it said it can't for now; a connection lost during LOGIN is
    /// lost, as any is. A user or a password holding a line break or NUL is never sent, since it would end LOGIN's
    /// line and start another.
    pub fn login(mut self, user: &str, password: &Secret) -> Result<Session, Error> {
        let unsendable = |s: &str| s.contains(['\r', '\n', '\0']);
        if unsendable(user) || unsendable(password.expose()) {
            return Err(Error::Refused("Unsendable"));
        }
        let mut command = Vec::with_capacity(16 + user.len() + password.expose().len());
        command.extend_from_slice(b"LOGIN ");
        command.extend_from_slice(quote(user).as_bytes());
        command.push(b' ');
        let mut quoted = quote(password.expose()).into_bytes();
        command.extend_from_slice(&quoted);
        quoted.fill(0);
        let answer = self.connection.command(&command);
        command.fill(0);
        let answer = answer?;
        if answer.status != "OK" {
            return Err(login_failed(&answer.text));
        }
        self.connection.learn_capabilities(&answer.text)?;
        Ok(Session::on(self.connection))
    }

    /// The mechanism `authenticate` would send a token by: OAUTHBEARER where the server offers it, else XOAUTH2.
    pub fn bearer(&self) -> Option<Bearer> {
        Bearer::offered(&self.connection.capabilities)
    }

    /// Log in with `token`, an OAuth access token, in place of a password (`sasl`). A server that offers neither
    /// mechanism is refused before anything is sent (`NoTokenLogin`), as a user or a token that can't be sent is
    /// (`Unsendable`). A token the server refused, by a NO or by closing the connection, is `LoginTokenRefused`, which
    /// a fresh token may cure; `LoginUnavailable` when it said it can't for now.
    pub fn authenticate(mut self, user: &str, token: &Secret) -> Result<Session, Error> {
        let bearer = self.bearer().ok_or(Error::Refused("NoTokenLogin"))?;
        let initial = self.connection.capabilities.iter().any(|c| c == "SASL-IR");
        let mut response = bearer.initial_response(user, token.expose())?;
        let answer = self.connection.sasl_exchange(bearer, &response, initial);
        response.fill(0);
        let answer = answer?;
        if answer.status != "OK" {
            return Err(sasl::refused(&answer.text));
        }
        self.connection.learn_capabilities(&answer.text)?;
        Ok(Session::on(self.connection))
    }
}

/// Gmail's refusals of a LOGIN, each by the words its answer says it in, and the class it comes to: an App Password
/// needed where a Google password was typed (which is all an account with Advanced Protection, or one whose Workspace
/// admin switched App Passwords off, hears too), a sign-in Google wants made on the web first, and IMAP switched off.
const GOOGLE_SAYS: [(&str, &[&str]); 3] = [
    ("LoginNeedsAppPassword", &["application-specific password", "log in via your web browser"]),
    ("LoginNeedsWebSignIn", &["[webalert", "web login required"]),
    ("LoginImapOff", &["imap access is disabled", "not enabled for imap"]),
];

/// What a server's NO or BAD to LOGIN, with the rest of its line `said`, comes to: a refusal, unless the server says
/// it can't for now ([UNAVAILABLE], RFC 5530), which is no word on the credential
/// (`mm_accounts::login_hold::refuses`). A refusal Gmail names is its own class, which says what to do
/// (`mm_accounts::connections::quiet`), and holds nothing it said.
fn login_failed(said: &str) -> Error {
    let low = said.to_ascii_lowercase();
    if low.contains("[unavailable]") {
        return Error::Unreachable("LoginUnavailable");
    }
    let google = GOOGLE_SAYS.iter().find(|(_, words)| words.iter().any(|w| low.contains(w)));
    Error::Unreachable(google.map_or("LoginRefused", |(class, _)| class))
}

/// An IMAP quoted string.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A logged-in connection.
#[derive(Debug)]
pub struct Session {
    pub(crate) connection: Connection,
    /// How many messages the selected folder held when it was selected.
    pub(crate) exists: u32,
    /// Whether it lets a message go, as its SELECT said.
    pub(crate) lets_go: bool,
}

impl Session {
    pub(crate) fn on(connection: Connection) -> Session {
        Session { connection, exists: 0, lets_go: false }
    }

    /// The server's capabilities, as it listed them once logged in.
    pub fn capabilities(&self) -> &[String] {
        &self.connection.capabilities
    }

    /// Have the system probe the connection once it has been quiet a minute, as IDLE's is: a connection kept between
    /// jobs sits quiet, and one a sleep or a change of network left dead is then known within about two minutes,
    /// rather than when the next command waits out its limit. A connection the system won't probe still works.
    pub fn keep_alive(&self) {
        let _ = self.connection.wire.stream.keep_alive(
            crate::idle::PROBE_AFTER,
            crate::idle::PROBE_EVERY,
            crate::idle::PROBES,
        );
    }

    fn list(&mut self) -> Result<Vec<Folder>, Error> {
        let answer = self.connection.command(b"LIST \"\" \"*\"")?;
        if answer.status != "OK" {
            return Err(Error::Refused("ListRefused"));
        }
        let lines: Vec<_> = answer.untagged.into_iter().filter_map(|r| head_and_literal(r, "* LIST ")).collect();
        Ok(list::parse_list(&lines))
    }

    fn status_of(&mut self, folder: &str) -> Result<(i64, i64), Error> {
        let argument = list::mailbox_arg(folder).ok_or(Error::Refused("BadMailbox"))?;
        let answer = self.connection.command(format!("STATUS {argument} (UNSEEN MESSAGES)").as_bytes())?;
        if answer.status != "OK" {
            return Err(Error::Refused("StatusRefused"));
        }
        let (mut unseen, mut total) = (0, 0);
        for response in &answer.untagged {
            let text: Vec<&str> =
                response.iter().filter_map(|p| if let Piece::Text(t) = p { Some(t.as_str()) } else { None }).collect();
            let Some(first) = text.first() else { continue };
            if strip_prefix_ignoring_case(first, "* STATUS ").is_none() {
                continue;
            }
            let joined = text.join(" ");
            let Some(open) = joined.rfind('(') else { continue };
            let items: Vec<&str> = joined[open + 1..].trim_end_matches(')').split_whitespace().collect();
            for pair in items.chunks(2) {
                if let [name, value] = pair
                    && let Ok(value) = value.parse::<i64>()
                {
                    match name.to_ascii_uppercase().as_str() {
                        "UNSEEN" => unseen = value,
                        "MESSAGES" => total = value,
                        _ => {}
                    }
                }
            }
        }
        Ok((unseen, total))
    }
}

impl MailSession for Session {
    fn folders(&mut self) -> Result<Vec<Folder>, SessionError> {
        Ok(self.list()?)
    }

    fn status(&mut self, folder: &str) -> Result<(i64, i64), SessionError> {
        Ok(self.status_of(folder)?)
    }

    fn logout(&mut self) {
        let _ = self.connection.command(b"LOGOUT");
        self.connection.wire.stream.close_notify();
    }
}

#[cfg(test)]
mod tests;
