//! What MailMind writes to an IMAP server, read as the bytes the server reads (docs/security.md): whatever a folder
//! name, a Message-ID, a label, a flag, a header's name, a date or a sender search holds, no CR, LF or NUL reaches
//! the wire inside a command. A line break would end the command and start another of the sender's choosing, and a
//! sender can fold the Message-ID header so the ID stored holds one. A LOGIN whose user or password holds one is
//! never sent, and any other password goes as one quoted string.
//!
//! `mm-imap`'s `tests/quoting.rs` holds `mailbox_arg`, `imap_quote` and `gmail_labels` on their own; here every
//! command a session sends goes over TLS to a server on loopback that writes down each byte it is sent, and says OK
//! to whatever it can read. A message's own bytes are the one thing that may hold line ends, in APPEND's literal.
//!
//! The strings come from a fixed seed, so a failure is the same on every run and names its command and its string.

#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_imap::{Endpoint, Error, Server, Session};
use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_mailbox::ports::MailSession;
use mm_mailbox::session::{MailServer, Search, ServerError};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

const USER: &str = "dee@example.test";
const PASSWORD: &str = "app-password";
/// The message APPEND sends: the only bytes on the wire that may hold a line end.
const RAW: &[u8] = b"From: dee@example.test\r\nSubject: A draft\r\n\r\nHello\r\n";
/// What a sender would have a line break do.
const INJECTED: &str = "\r\nA1 DELETE INBOX";

/// The loopback and nothing else.
#[derive(Debug)]
struct Loopback;

impl Outside for Loopback {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(host.to_owned())) }
    }

    fn run(&self, program: &str) -> Result<(), Tripped> {
        Err(Tripped(program.to_owned()))
    }
}

/// A server that keeps every byte each connection sent it, in the order connections came.
struct Recorder {
    port: u16,
    heard: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Recorder {
    fn start() -> Recorder {
        let key = KeyPair::generate().unwrap();
        let cert = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap().self_signed(&key).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let recorder = Recorder { port: listener.local_addr().unwrap().port(), heard: Arc::default() };
        let heard = recorder.heard.clone();
        std::thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { return };
                let id = {
                    let mut heard = heard.lock().unwrap();
                    heard.push(Vec::new());
                    heard.len() - 1
                };
                let tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), tcp);
                let heard = heard.clone();
                std::thread::spawn(move || {
                    let _ = serve(BufReader::new(tls), &heard, id);
                });
            }
        });
        recorder
    }

    /// Everything the connection `id` has sent so far.
    fn heard(&self, id: usize) -> Vec<u8> {
        self.heard.lock().unwrap()[id].clone()
    }

    fn connections(&self) -> usize {
        self.heard.lock().unwrap().len()
    }

    fn connect(&self) -> Server {
        let at = Endpoint { host: "127.0.0.1", port: self.port, starttls: false, loopback: true };
        Server::connect(&Loopback, at, Duration::from_secs(10), &Arc::default()).unwrap()
    }

    /// A session logged in on a connection of its own, and which connection that is.
    fn session(&self) -> (Session, usize) {
        let id = self.connections();
        (self.connect().login(USER, &Secret::new(PASSWORD.to_owned())).unwrap(), id)
    }
}

/// Read lines and literals as a server does, keep each byte, and say OK to every line that starts with a tag: the
/// one a literal's command began with, once the literal and the rest of its line have come.
fn serve(
    mut io: BufReader<StreamOwned<ServerConnection, std::net::TcpStream>>,
    heard: &Mutex<Vec<Vec<u8>>>,
    id: usize,
) -> std::io::Result<()> {
    let say = |io: &mut BufReader<StreamOwned<ServerConnection, std::net::TcpStream>>, said: String| {
        let stream = io.get_mut();
        stream.write_all(said.as_bytes())?;
        stream.flush()
    };
    say(&mut io, "* OK [CAPABILITY IMAP4rev1 MOVE UIDPLUS] ready\r\n".to_owned())?;
    let mut waiting: Option<String> = None;
    loop {
        let mut line = Vec::new();
        if io.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        heard.lock().unwrap()[id].extend_from_slice(&line);
        let text = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_owned();
        let tag = waiting.take().unwrap_or_else(|| text.split(' ').next().unwrap_or_default().to_owned());
        if let Some(size) = literal_size(text.as_bytes()) {
            say(&mut io, "+ go ahead\r\n".to_owned())?;
            let mut literal = vec![0; size];
            io.read_exact(&mut literal)?;
            heard.lock().unwrap()[id].extend_from_slice(&literal);
            waiting = Some(tag);
            continue;
        }
        say(&mut io, format!("{tag} OK [CAPABILITY IMAP4rev1 MOVE UIDPLUS] done\r\n"))?;
    }
}

/// The length the `{n}` closing a command line announces.
fn literal_size(line: &[u8]) -> Option<usize> {
    let line = std::str::from_utf8(line).ok()?;
    let open = line.strip_suffix('}')?.rfind('{')?;
    line[open + 1..line.len() - 1].parse().ok()
}

/// The number in a command line's tag (`MM7 SELECT ...` is 7): this client's tags count up from 1.
fn tag_of(line: &[u8]) -> Option<u32> {
    let line = std::str::from_utf8(line).ok()?;
    let (tag, rest) = line.split_once(' ')?;
    let number = tag.strip_prefix("MM")?;
    (number.bytes().all(|b| b.is_ascii_digit()) && rest.starts_with(|c: char| c.is_ascii_uppercase()))
        .then(|| number.parse().ok())?
}

fn shown(bytes: &[u8]) -> String {
    format!("{:?}", String::from_utf8_lossy(bytes))
}

/// What is wrong with what one connection sent, read as the stream a server reads. A line break in an argument shows
/// as a line ending early, and what follows it as no command of this connection's: it has no tag of its own, in
/// turn. A literal is the message and nothing else.
fn faults(stream: &[u8]) -> Vec<String> {
    let mut wrong = Vec::new();
    let (mut at, mut starting, mut last) = (0, true, 0);
    while at < stream.len() {
        let end = stream[at..].iter().position(|&b| b == b'\n').map_or(stream.len(), |i| at + i + 1);
        let line = &stream[at..end];
        at = end;
        if starting {
            match tag_of(line) {
                Some(n) if n > last => last = n,
                _ => wrong.push(format!("not a command of this connection's: {}", shown(line))),
            }
        }
        let body = line.strip_suffix(b"\r\n");
        if body.is_none_or(|body| body.iter().any(|b| matches!(b, b'\r' | b'\n' | 0))) {
            wrong.push(format!("a stray line end or NUL: {}", shown(line)));
        }
        let size = literal_size(body.unwrap_or(line));
        starting = size.is_none();
        if let Some(size) = size {
            let literal = &stream[at..stream.len().min(at + size)];
            at += literal.len();
            if literal != RAW {
                wrong.push(format!("a literal that isn't the message: {}", shown(literal)));
            }
        }
    }
    wrong
}

#[test]
fn a_stray_line_break_is_seen() {
    // So that a clean wire below means a clean wire.
    let append = [format!("MM2 APPEND \"Drafts\" {{{}}}\r\n", RAW.len()).as_bytes(), RAW, b"\r\nMM3 NOOP\r\n"].concat();
    for clean in [b"MM1 SELECT \"INBOX\"\r\nMM2 NOOP\r\n".as_slice(), b"MM1 SELECT \"{5}\"\r\n", &append] {
        assert_eq!(faults(clean), Vec::<String>::new(), "{}", shown(clean));
    }
    for broken in [
        b"MM1 SELECT \"INBOX\r\nA1 DELETE INBOX\"\r\n".as_slice(),
        b"MM1 SELECT \"INBOX\r\nMM1 DELETE INBOX\"\r\n",
        b"MM1 SELECT \"INBOX\r\nMM2 DELETE INBOX\"\r\nMM2 NOOP\r\n",
        b"MM1 SELECT \"INBOX\nX\"\r\n",
        b"MM1 SELECT \"IN\rBOX\"\r\n",
        b"MM1 SELECT \"IN\0BOX\"\r\n",
        b"MM1 SELECT {3}\r\na\nb\r\n",
        b"MM1 SELECT \"INBOX\"",
        b"mm1 select \"INBOX\"\r\n",
    ] {
        assert!(!faults(broken).is_empty(), "{}", shown(broken));
    }
}

/// What ends a quoted string, a line or a command, or bends one, and a little of everything else.
const NASTY: &[&str] = &[
    "\r",
    "\n",
    "\r\n",
    "\0",
    INJECTED,
    "\n* OK",
    "\"",
    "\\",
    "\\\"",
    "{5}",
    "{5+}",
    " ",
    "(",
    ")",
    "%",
    "*",
    "]",
    "INBOX",
    "Archive",
    "<m@example.test>",
    "\\Seen",
    "\u{e9}",
    "\u{65e5}\u{672c}",
];

/// xorshift64*: enough to spread strings over `NASTY`, the same on every run.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
    }
}

/// Every string of up to two pieces of `NASTY`, then 600 drawn ones of up to six.
fn values() -> Vec<String> {
    let n = NASTY.len();
    let mut out = vec![String::new()];
    out.extend(NASTY.iter().map(|&one| one.to_owned()));
    out.extend(NASTY.iter().flat_map(|a| NASTY.iter().map(move |b| format!("{a}{b}"))));
    let mut draw = Draw(0x6d61_696c_6d69_6e64);
    out.extend((0..600).map(|_| (0..1 + draw.below(6)).map(|_| NASTY[draw.below(n)]).collect::<String>()));
    out
}

/// How a call went: the server did it, or it was refused.
type Went = Result<(), ServerError>;

fn status(s: &mut Session, folder: &str) -> Went {
    // A session's own refusal is a failure of the class; a lost connection is unreachable.
    match MailSession::status(s, folder) {
        Ok(_) => Ok(()),
        Err(mm_mailbox::ports::SessionError::Unreachable(class)) => Err(ServerError::Unreachable(class)),
        Err(_) => Err(ServerError::Refused("BadMailbox")),
    }
}

/// Every call of a session that takes a value someone else chose, by name.
type Call = fn(&mut Session, &str) -> Went;

const CALLS: &[(&str, Call)] = &[
    ("examine", |s, v| s.select(v, true).map(drop)),
    ("select", |s, v| s.select(v, false).map(drop)),
    ("status", status),
    ("copy", |s, v| s.copy(&[7], v).map(drop)),
    ("move", |s, v| s.uid_move(&[7], v).map(drop)),
    ("append to", |s, v| s.append(v, RAW, &["\\Seen"], None).map(drop)),
    ("append with the flag", |s, v| s.append("Drafts", RAW, &[v], None).map(drop)),
    ("append with the date", |s, v| s.append("Drafts", RAW, &[], Some(v)).map(drop)),
    ("create", |s, v| s.create_folder(v)),
    ("rename", |s, v| s.rename_folder(v, "Archive")),
    ("rename to", |s, v| s.rename_folder("Archive", v)),
    ("delete", |s, v| s.delete_folder(v)),
    ("search by message id", |s, v| s.search(Search::MessageId(v)).map(drop)),
    ("search by message id, undeleted", |s, v| s.search(Search::UndeletedMessageId(v)).map(drop)),
    ("search by sender", |s, v| s.search(Search::UndeletedFrom(v)).map(drop)),
    ("add the flag", |s, v| s.store_flags(&[7], true, &[v])),
    ("remove the flag", |s, v| s.store_flags(&[7], false, &[v])),
    ("add the label", |s, v| s.store_labels(&[7], true, &[v])),
    ("remove the labels", |s, v| s.store_labels(&[7], false, &["\\Inbox", v])),
    ("headers with the field", |s, v| s.headers(&[7], &["MESSAGE-ID", v], false).map(drop)),
];

#[test]
fn no_call_puts_a_line_break_or_nul_on_the_wire_and_one_holding_either_is_refused_before_anything_is_sent() {
    let recorder = Recorder::start();
    let values = values();
    let (mut sent, mut refused) = (0, 0);
    for (name, call) in CALLS {
        let (mut s, id) = recorder.session();
        for value in &values {
            let before = recorder.heard(id).len();
            let went = call(&mut s, value);
            let after = recorder.heard(id).len();
            match went {
                Ok(()) => {
                    assert!(!value.contains(['\r', '\n', '\0']), "{name} sent {value:?}");
                    assert!(after > before, "{name} of {value:?} went, with nothing sent");
                    sent += 1;
                }
                Err(ServerError::Refused(class)) => {
                    assert!(matches!(class, "BadMailbox" | "BadValue"), "{name} of {value:?} was refused as {class}");
                    assert_eq!(after, before, "{name} refused {value:?} once it had sent some of it");
                    refused += 1;
                }
                Err(other) => panic!("{name} of {value:?}: {other:?}"),
            }
        }
        // A command more, so everything before it has been read and answered.
        s.noop().unwrap();
        assert_eq!(faults(&recorder.heard(id)), Vec::<String>::new(), "{name}");
    }
    assert!(sent > 1000 && refused > 1000, "the strings reach both: {sent} sent, {refused} refused");
}

#[test]
fn a_message_id_is_one_argument_whatever_it_holds() {
    let recorder = Recorder::start();
    let (mut s, id) = recorder.session();
    let mut asked = Vec::new();
    for message_id in
        ["<a(b@example.test>", "<a)b@example.test>", "{5}", "<a b@example.test>", "<a\"b\\c@example.test>"]
    {
        s.search(Search::MessageId(message_id)).unwrap();
        let quoted = message_id.replace('\\', "\\\\").replace('"', "\\\"");
        asked.push(format!("UID SEARCH HEADER Message-ID \"{quoted}\"\r\n"));
    }
    let heard = String::from_utf8(recorder.heard(id)).unwrap();
    let lines: Vec<&str> = heard.split_inclusive('\n').skip(1).collect();
    let commands: Vec<&str> = lines.iter().map(|line| line.split_once(' ').unwrap().1).collect();
    assert_eq!(commands, asked);
    assert_eq!(faults(heard.as_bytes()), Vec::<String>::new());
}

#[test]
fn a_login_holding_a_line_break_or_nul_is_refused_with_nothing_sent() {
    let recorder = Recorder::start();
    let injected_user = format!("{USER}{INJECTED}");
    let injected_password = format!("{PASSWORD}{INJECTED}");
    for (user, password) in [
        (injected_user.as_str(), PASSWORD),
        (USER, injected_password.as_str()),
        ("dee@example.test\0", PASSWORD),
        (USER, "app\npassword"),
        (USER, "app\rpassword"),
        (USER, "app-password\r\n"),
    ] {
        let id = recorder.connections();
        let server = recorder.connect();
        let refused = server.login(user, &Secret::new(password.to_owned())).unwrap_err();
        assert_eq!(refused, Error::Refused("Unsendable"), "{user:?} {password:?}");
        // The connection is closed with the refusal: what the server read of it is all there will be.
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(shown(&recorder.heard(id)), shown(b""), "{user:?} {password:?}");
    }
}

#[test]
fn a_password_goes_as_one_quoted_string_whatever_else_it_holds() {
    let recorder = Recorder::start();
    for (password, quoted) in [
        ("pa\"ss word", "pa\\\"ss word"),
        ("back\\slash\\", "back\\\\slash\\\\"),
        ("{5}", "{5}"),
        ("\" MM2 DELETE INBOX", "\\\" MM2 DELETE INBOX"),
        ("p\u{e4}ss) (w\u{f6}rd", "p\u{e4}ss) (w\u{f6}rd"),
    ] {
        let id = recorder.connections();
        let mut s = recorder.connect().login(USER, &Secret::new(password.to_owned())).unwrap();
        s.noop().unwrap();
        let heard = String::from_utf8(recorder.heard(id)).unwrap();
        assert_eq!(heard, format!("MM1 LOGIN \"{USER}\" \"{quoted}\"\r\nMM2 NOOP\r\n"), "{password:?}");
        assert_eq!(faults(heard.as_bytes()), Vec::<String>::new());
    }
}
