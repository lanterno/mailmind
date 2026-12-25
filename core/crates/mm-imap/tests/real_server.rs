//! The session's contract against an IMAP server it is told of: a real one (Dovecot in Docker), and the tests' fake
//! (`tests/fakes/imap_server.py`), held to the same cases so the fake can't drift from what a real server does.
//! `just test-dovecot` starts each and runs this file against it; `just test-imap-fake` the fake alone, with no Docker.
//!
//! Every other test of the session plays a server from a script, or runs the app against the fake, which is
//! MailMind's own reading of IMAP: a case those pass can still fail on a real server. These hold what the Mailbox is
//! promised (`mm_mailbox::session`), and see what each call left through a connection of the test's own (`Own`),
//! which shares nothing with the session but the socket and TLS under it.
//!
//! The server is named by variables, which only those recipes set:
//!
//! | Variable | What it says |
//! | --- | --- |
//! | `MAILMIND_TEST_IMAP_HOST`, `MAILMIND_TEST_IMAP_PORT` | Where the server listens |
//! | `MAILMIND_TEST_IMAP_TLS` | `starttls`, or `implicit` for TLS from the first byte |
//! | `MAILMIND_TEST_IMAP_CERT` | A PEM file holding the certificate the server presents: its pin, checked before a password goes, as a loopback server's is |
//! | `MAILMIND_TEST_IMAP_USER`, `MAILMIND_TEST_IMAP_PASSWORD` | The user every case logs in as |
//! | `MAILMIND_TEST_IMAP_OTHER_USER`, `MAILMIND_TEST_IMAP_OTHER_PASSWORD` | A second user, with a mailbox of its own and a password holding a quote, a backslash and a space |
//!
//! Every test here is ignored, so `cargo test` runs none of them and says so; the recipes run them with `--ignored`,
//! and a run that way with the variables unset fails saying which is missing. Each case empties the user's mailbox
//! before it starts, so a user must be at example.test, which no real mailbox is: the file refuses any other. The
//! cases run one at a time, whatever `--test-threads` says, since they share that mailbox.
//!
//! The server gives each user the six folders a plain account has (INBOX, Sent, Drafts, Archive, Junk and Trash, each
//! marked with its special use), with `/` between a folder and the ones inside it.
//!
//! Where Dovecot and the fake answer differently and the session is promised neither answer, a case takes both and
//! says so where it does: a SELECT of a folder that isn't there (Dovecot's NO has no `[NONEXISTENT]`, the fake's has)
//! and a STORE in a folder opened read-only (Dovecot says OK and does nothing, the fake NO). A connection that never
//! asked for CONDSTORE is said a mod-sequence by Dovecot once a folder keeps them and never by the fake, so the case
//! that reads one starts from a new folder.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mm_imap::{Endpoint, Error, Server, Session};
use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_kernel::when::days_from_civil;
use mm_mailbox::ports::MailSession;
use mm_mailbox::session::{
    MailServer, ReadOnly, Search, ServerError, by_message_id, find_role, move_by_copy, move_to, select_or_gone,
};
use mm_net::Stream;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

/// How long a connection waits for the server to answer.
const LIMIT: Duration = Duration::from_secs(20);

/// The folders the server gives every user, which a case's start empties and never deletes.
const STANDARD: [&str; 6] = ["INBOX", "Sent", "Drafts", "Archive", "Junk", "Trash"];

// ── the server the variables name ────────────────────────────────────────────────────────────────────────────────────

struct Told {
    host: String,
    port: u16,
    starttls: bool,
    /// The DER bytes of the certificate the server presents.
    certificate: Vec<u8>,
    user: String,
    password: String,
    other_user: String,
    other_password: String,
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: `just test-dovecot` starts a server and sets it"))
}

/// A user whose mailbox a case may empty: one at example.test, which is no one's.
fn fictional(name: &str) -> String {
    let user = variable(name);
    assert!(user.ends_with("@example.test"), "{name} must be a user at example.test: each case empties its mailbox");
    user
}

static TOLD: LazyLock<Told> = LazyLock::new(|| {
    let certificate = CertificateDer::from_pem_file(variable("MAILMIND_TEST_IMAP_CERT")).unwrap();
    Told {
        host: variable("MAILMIND_TEST_IMAP_HOST"),
        port: variable("MAILMIND_TEST_IMAP_PORT").parse().unwrap(),
        starttls: match variable("MAILMIND_TEST_IMAP_TLS").as_str() {
            "starttls" => true,
            "implicit" => false,
            other => panic!("MAILMIND_TEST_IMAP_TLS is starttls or implicit, not {other}"),
        },
        certificate: certificate.as_ref().to_vec(),
        user: fictional("MAILMIND_TEST_IMAP_USER"),
        password: variable("MAILMIND_TEST_IMAP_PASSWORD"),
        other_user: fictional("MAILMIND_TEST_IMAP_OTHER_USER"),
        other_password: variable("MAILMIND_TEST_IMAP_OTHER_PASSWORD"),
    }
});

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

/// The server, connected to as the app connects to one on this machine: TLS started, nothing sent that names a user.
fn reached() -> Server {
    let endpoint = Endpoint { host: &TOLD.host, port: TOLD.port, starttls: TOLD.starttls, loopback: true };
    Server::connect(&Open, endpoint, LIMIT, &Arc::default()).unwrap()
}

/// A session logged in as `user`, the server's certificate checked against its pin before the password went.
fn open_as(user: &str, password: &str) -> Result<Session, Error> {
    let server = reached();
    assert_eq!(server.certificate(), TOLD.certificate, "the server presented another certificate than the one pinned");
    server.login(user, &Secret::new(password.to_owned()))
}

fn open() -> Session {
    open_as(&TOLD.user, &TOLD.password).unwrap()
}

// ── the test's own connection ────────────────────────────────────────────────────────────────────────────────────────

/// What the server said to one command: each untagged response (a literal's bytes in place after the line that
/// announced it), and the tagged line.
struct Heard {
    untagged: Vec<String>,
    tagged: String,
}

impl Heard {
    fn ok(&self) -> bool {
        self.tagged.split_whitespace().nth(1).is_some_and(|status| status.eq_ignore_ascii_case("OK"))
    }
}

/// The test's own connection to the server, to set a case up and to see what the session left behind: IMAP written
/// out by hand, so nothing of the session's reading or writing is in what it says. A folder's name is given as the
/// session is given one, in LIST's form.
struct Own {
    stream: Stream,
    unread: Vec<u8>,
    asked: u32,
}

/// The first number after `before` in `text`.
fn number_after(text: &str, before: &str) -> u32 {
    let rest = &text[text.find(before).unwrap_or_else(|| panic!("no {before:?} in {text:?}")) + before.len()..];
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().unwrap()
}

/// What stands between `before` and the next `after` in `text`.
fn between<'a>(text: &'a str, before: &str, after: &str) -> &'a str {
    let rest = &text[text.find(before).unwrap_or_else(|| panic!("no {before:?} in {text:?}")) + before.len()..];
    &rest[..rest.find(after).unwrap()]
}

/// The length a line's closing `{n}` announces.
fn announced(line: &str) -> Option<usize> {
    let open = line.strip_suffix('}')?.rfind('{')?;
    line[open + 1..line.len() - 1].parse().ok()
}

impl Own {
    fn over(stream: Stream) -> Own {
        Own { stream, unread: Vec::new(), asked: 0 }
    }

    /// Logged in as `user`, over TLS started the way the variables say.
    fn login(user: &str, password: &str) -> Own {
        let tcp = mm_net::connect(&TOLD.host, TOLD.port, LIMIT).unwrap();
        let config = mm_net::tls::config(true).unwrap();
        let name = mm_net::server_name(&TOLD.host).unwrap();
        let mut own = if TOLD.starttls {
            let mut plain = Own::over(Stream::Plain(tcp));
            assert!(plain.response().starts_with("* OK"));
            plain.ask("STARTTLS");
            let Stream::Plain(tcp) = plain.stream else { unreachable!("TLS hasn't started") };
            Own::over(mm_net::handshake(config, name, tcp).unwrap())
        } else {
            let mut own = Own::over(mm_net::handshake(config, name, tcp).unwrap());
            assert!(own.response().starts_with("* OK"));
            own
        };
        let password = password.replace('\\', "\\\\").replace('"', "\\\"");
        assert!(own.said(&format!("LOGIN \"{user}\" \"{password}\"")).ok(), "the test's own login was refused");
        own
    }

    fn fill(&mut self) {
        let mut chunk = [0u8; 8192];
        let n = self.stream.read(&mut chunk).unwrap();
        assert!(n > 0, "the server closed the test's own connection");
        self.unread.extend_from_slice(&chunk[..n]);
    }

    fn line(&mut self) -> String {
        loop {
            if let Some(at) = self.unread.windows(2).position(|w| w == b"\r\n") {
                let line: Vec<u8> = self.unread.drain(..at + 2).collect();
                return String::from_utf8_lossy(&line[..at]).into_owned();
            }
            self.fill();
        }
    }

    /// One response: its line and, after each literal a line announces, the literal and the line that follows it.
    fn response(&mut self) -> String {
        let mut whole = String::new();
        loop {
            let line = self.line();
            whole.push_str(&line);
            let Some(n) = announced(&line) else { return whole };
            while self.unread.len() < n {
                self.fill();
            }
            let literal: Vec<u8> = self.unread.drain(..n).collect();
            whole.push_str("\r\n");
            whole.push_str(&String::from_utf8_lossy(&literal));
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
        self.stream.write_all(b"\r\n").unwrap();
        self.stream.flush().unwrap();
    }

    fn until(&mut self, tag: &str) -> Heard {
        let mut untagged = Vec::new();
        loop {
            let response = self.response();
            if response.strip_prefix(tag).is_some_and(|rest| rest.starts_with(' ')) {
                return Heard { untagged, tagged: response };
            }
            untagged.push(response);
        }
    }

    fn next_tag(&mut self) -> String {
        self.asked += 1;
        format!("own{}", self.asked)
    }

    /// Send `command` and read to its tagged answer, whatever that is.
    fn said(&mut self, command: &str) -> Heard {
        let tag = self.next_tag();
        self.send(format!("{tag} {command}").as_bytes());
        self.until(&tag)
    }

    /// The same, for a command the server must take.
    fn ask(&mut self, command: &str) -> Heard {
        let heard = self.said(command);
        assert!(heard.ok(), "the test's own {command:?} was answered {:?}", heard.tagged);
        heard
    }

    /// Each folder LIST names, in LIST's form: Dovecot writes a name bare where it can, the fake always in quotes.
    fn listed(&mut self) -> Vec<String> {
        let heard = self.ask("LIST \"\" \"*\"");
        let named = heard.untagged.iter().filter_map(|r| r.strip_prefix("* LIST ")?.split_once(") \"/\" "));
        let bare = |name: &str| name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(name).to_owned();
        named.map(|(_, name)| bare(name)).collect()
    }

    /// Leave the user's mailbox as the server first gave it: the standard folders, each empty, and no other.
    fn empty(&mut self) {
        let mut names = self.listed();
        names.sort_by_key(|name| std::cmp::Reverse(name.len())); // a folder after the ones inside it
        for name in names {
            if STANDARD.contains(&name.as_str()) {
                self.ask(&format!("SELECT \"{name}\""));
                self.ask("UID STORE 1:* +FLAGS.SILENT (\\Deleted)");
                self.ask("CLOSE");
            } else {
                self.ask(&format!("DELETE \"{name}\""));
            }
        }
    }

    fn create(&mut self, folder: &str) {
        self.ask(&format!("CREATE \"{folder}\""));
    }

    /// Append `raw` to `folder` with `flags`, arrived `when` (an IMAP date-time) or now. Its UID there.
    fn seed_at(&mut self, folder: &str, raw: &[u8], flags: &[&str], when: Option<&str>) -> u32 {
        let tag = self.next_tag();
        let when = when.map(|when| format!(" \"{when}\"")).unwrap_or_default();
        self.send(format!("{tag} APPEND \"{folder}\" ({}){when} {{{}}}", flags.join(" "), raw.len()).as_bytes());
        let go_ahead = self.response();
        assert!(go_ahead.starts_with('+'), "the test's own APPEND was answered {go_ahead:?}");
        self.send(raw);
        let heard = self.until(&tag);
        assert!(heard.ok(), "the test's own APPEND was answered {:?}", heard.tagged);
        number_after(&heard.tagged[heard.tagged.find("APPENDUID ").unwrap() + "APPENDUID ".len()..], " ")
    }

    fn seed(&mut self, folder: &str, raw: &[u8], flags: &[&str]) -> u32 {
        self.seed_at(folder, raw, flags, None)
    }

    /// Messages 1 to `n` appended to INBOX, unread. Their UIDs.
    fn seed_inbox(&mut self, n: u32) -> Vec<u32> {
        (1..=n).map(|i| self.seed("INBOX", &message(i), &[])).collect()
    }

    /// Set `flag` on the message at `uid` in `folder`, as another mail client would.
    fn flag(&mut self, folder: &str, uid: u32, flag: &str) {
        self.ask(&format!("SELECT \"{folder}\""));
        self.ask(&format!("UID STORE {uid} +FLAGS.SILENT ({flag})"));
        self.ask("CLOSE");
    }

    /// What `folder` holds now, by UID: each message's subject and its flags (but for \Recent, which is the server's
    /// to give).
    fn holds(&mut self, folder: &str) -> BTreeMap<u32, (String, BTreeSet<String>)> {
        self.ask(&format!("EXAMINE \"{folder}\""));
        let heard = self.ask("UID FETCH 1:* (FLAGS BODY.PEEK[HEADER.FIELDS (SUBJECT)])");
        self.ask("CLOSE");
        let fetched = heard.untagged.iter().filter(|r| r.contains("BODY[HEADER.FIELDS"));
        fetched
            .map(|r| {
                let flags = between(r, "FLAGS (", ")").split_whitespace().filter(|f| *f != "\\Recent");
                let subject = between(r, "Subject: ", "\r\n").to_owned();
                (number_after(r, "UID "), (subject, flags.map(str::to_owned).collect()))
            })
            .collect()
    }

    /// The subjects of what `folder` holds, in UID order.
    fn subjects(&mut self, folder: &str) -> Vec<String> {
        self.holds(folder).into_values().map(|(subject, _)| subject).collect()
    }

    /// The flags of the message at `uid` in `folder`.
    fn flags(&mut self, folder: &str, uid: u32) -> BTreeSet<String> {
        self.holds(folder).remove(&uid).unwrap().1
    }
}

/// One case's start: no other case running, and the user's mailbox emptied through the test's own connection.
struct Case {
    own: Own,
    _alone: MutexGuard<'static, ()>,
}

fn case() -> Case {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut own = Own::login(&TOLD.user, &TOLD.password);
    own.empty();
    Case { own, _alone: alone }
}

// ── what the cases share ─────────────────────────────────────────────────────────────────────────────────────────────

fn message_with_id(n: u32, id: &str) -> Vec<u8> {
    format!(
        "From: Sender {n} <s{n}@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: Message {n}\r\n\
         Date: Mon, 02 Nov 2026 12:{n:02}:00 +0000\r\nMessage-ID: {id}\r\n\r\nBody {n}.\r\n"
    )
    .into_bytes()
}

fn message(n: u32) -> Vec<u8> {
    message_with_id(n, &format!("<m{n}@example.test>"))
}

fn messages(numbers: &[u32]) -> Vec<String> {
    numbers.iter().map(|n| format!("Message {n}")).collect()
}

fn flags(named: &[&str]) -> BTreeSet<String> {
    named.iter().map(|flag| (*flag).to_owned()).collect()
}

/// The flags a session read, but for \Recent.
fn read_flags(session: &mut Session, uid: u32) -> BTreeSet<String> {
    let mut read = session.flags(&[uid]).unwrap();
    read.remove(&uid).unwrap().into_iter().filter(|flag| flag != "\\Recent").collect()
}

fn refused<T: std::fmt::Debug>(answer: Result<T, ServerError>) -> bool {
    matches!(answer, Err(ServerError::Refused(_)))
}

/// Unix seconds at `hour`:`minute` UTC on a day.
fn at(year: i64, month: u32, day: u32, hour: i64, minute: i64) -> i64 {
    days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60
}

// ── logging in ───────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn the_servers_certificate_is_in_hand_before_the_login_and_is_the_one_pinned() {
    let _case = case();
    let server = reached();
    assert_eq!(server.certificate(), TOLD.certificate);
    let mut s = server.login(&TOLD.user, &Secret::new(TOLD.password.clone())).unwrap();
    assert_eq!(s.noop(), Ok(()));
    s.logout();
    assert!(matches!(s.noop(), Err(ServerError::Unreachable(_))), "a session logged out takes no command");
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_refused_login_is_unreachable_and_names_no_one() {
    let _case = case();
    assert_eq!(open_as(&TOLD.user, "not-the-password").unwrap_err(), Error::Unreachable("LoginRefused"));
    assert_eq!(open_as("nobody@example.test", &TOLD.password).unwrap_err(), Error::Unreachable("LoginRefused"));
    // A user that would end LOGIN's line never reaches the server, which goes on answering.
    assert_eq!(open_as("ada@example.test\r\nA1 LOGOUT", &TOLD.password).unwrap_err(), Error::Refused("Unsendable"));
    assert_eq!(open().noop(), Ok(()));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn capabilities_are_what_the_server_says_once_logged_in() {
    let _case = case();
    // Dovecot's greeting names neither MOVE nor UIDPLUS; its answer to LOGIN does.
    let s = open();
    for offered in ["IMAP4REV1", "MOVE", "UIDPLUS", "IDLE", "SPECIAL-USE"] {
        assert!(s.capabilities().iter().any(|c| c == offered), "{offered} among {:?}", s.capabilities());
    }
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn each_user_logs_in_to_a_mailbox_of_its_own_whatever_its_password_holds() {
    let mut case = case();
    case.own.seed_inbox(1);
    // The second user's password is one LOGIN's quoted string has to carry with care.
    assert!(['"', '\\', ' '].iter().all(|odd| TOLD.other_password.contains(*odd)));
    let mut other = open_as(&TOLD.other_user, &TOLD.other_password).unwrap();
    other.select("INBOX", true).unwrap();
    assert_eq!(by_message_id(&mut other, "<m1@example.test>"), Ok(None));
    let mut s = open();
    s.select("INBOX", true).unwrap();
    assert!(by_message_id(&mut s, "<m1@example.test>").unwrap().is_some());
}

// ── folders ──────────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn each_role_is_the_folder_the_server_marks_for_it() {
    let _case = case();
    let mut s = open();
    for (role, name) in [
        ("inbox", "INBOX"),
        ("sent", "Sent"),
        ("drafts", "Drafts"),
        ("archive", "Archive"),
        ("junk", "Junk"),
        ("trash", "Trash"),
    ] {
        assert_eq!(find_role(&mut s, &[role]).unwrap().as_deref(), Some(name));
    }
    let folders = s.folders().unwrap();
    let junk = folders.iter().find(|f| f.name == "Junk").unwrap();
    assert!(junk.attributes.contains("\\junk") && junk.delimiter.as_deref() == Some("/"));
    assert!(folders.iter().all(|f| f.selectable()));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn odd_folder_names_come_back_as_list_gave_them_and_work_as_given() {
    let mut case = case();
    // Two words, a quote, a backslash, and "Café" as a server names it (modified UTF-7): each as LIST writes it.
    let odd = ["Two words", r#"Say \"hi\""#, r"Back\\slash", "Caf&AOk-", "Two words/And more"];
    for name in odd {
        case.own.create(name);
    }
    let mut s = open();
    let listed: BTreeSet<String> = s.folders().unwrap().into_iter().map(|f| f.name).collect();
    for name in odd {
        assert!(listed.contains(name), "{name} among {listed:?}");
        assert_eq!(s.status(name).unwrap(), (0, 0), "{name}");
        assert!(s.append(name, &message(1), &["\\Seen"], None).unwrap().is_some(), "{name}");
        assert_eq!(s.select(name, true).unwrap().exists, 1, "{name}");
        assert_eq!(s.status(name).unwrap(), (0, 1), "{name}");
    }
    let held: Vec<_> = case.own.holds(r#"Say \"hi\""#).into_values().collect();
    assert_eq!(held, [("Message 1".to_owned(), flags(&["\\Seen"]))]);
    // And a message goes to one by its name, as a filing sends it.
    let uid = case.own.seed_inbox(1)[0];
    s.select("INBOX", false).unwrap();
    assert_eq!(move_to(&mut s, &[uid], r#"Say \"hi\""#).map(drop), Ok(()));
    assert_eq!(case.own.subjects(r#"Say \"hi\""#), messages(&[1, 1]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_folder_is_made_renamed_and_deleted_by_its_name_as_list_gives_it() {
    let mut case = case();
    let mut s = open();
    let named = |own: &mut Own| -> BTreeSet<String> {
        own.listed().into_iter().filter(|name| !STANDARD.contains(&name.as_str())).collect()
    };
    assert_eq!(s.create_folder(r#"Say \"hi\""#), Ok(()));
    assert_eq!(named(&mut case.own), flags(&[r#"Say \"hi\""#]));
    assert!(refused(s.create_folder(r#"Say \"hi\""#)), "it is there already");
    assert_eq!(s.rename_folder(r#"Say \"hi\""#, "Caf&AOk- au lait"), Ok(()));
    assert_eq!(named(&mut case.own), flags(&["Caf&AOk- au lait"]));
    assert_eq!(s.delete_folder("Caf&AOk- au lait"), Ok(()));
    assert_eq!(named(&mut case.own), flags(&[]));
    assert!(refused(s.delete_folder("Caf&AOk- au lait")), "it has gone already");
    // A name that would end the command's string or its line is refused before it is sent.
    for unsendable in ["bare \" quote", "line\r\nbreak", "trailing \\"] {
        assert_eq!(s.create_folder(unsendable), Err(ServerError::Refused("BadMailbox")));
    }
    assert_eq!(named(&mut case.own), flags(&[]));
    assert_eq!(s.noop(), Ok(()));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn status_counts_unseen_and_all() {
    let mut case = case();
    case.own.seed_inbox(2);
    case.own.seed("INBOX", &message(3), &["\\Seen"]);
    assert_eq!(open().status("INBOX").unwrap(), (2, 3));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn select_says_how_many_the_uid_validity_and_the_next_uid() {
    let mut case = case();
    let uids = case.own.seed_inbox(2);
    let said = case.own.ask("EXAMINE \"INBOX\"");
    let validity = said.untagged.iter().find(|r| r.contains("[UIDVALIDITY ")).map(|r| number_after(r, "[UIDVALIDITY "));
    let mut s = open();
    for readonly in [true, false] {
        let selected = s.select("INBOX", readonly).unwrap();
        assert_eq!((selected.exists, selected.uidvalidity, selected.uidnext), (2, validity, Some(uids[1] + 1)));
    }
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_folder_that_is_not_there_is_gone_and_one_that_is_never_is() {
    let _case = case();
    let mut s = open();
    // Dovecot's NO to a SELECT of no such folder carries no [NONEXISTENT]: the LIST that leaves it out says so.
    assert!(refused(s.select("Nowhere", true)));
    assert!(select_or_gone(&mut s, "Nowhere", true).unwrap_err().is_gone());
    assert_eq!(select_or_gone(&mut s, "Archive", true).unwrap().exists, 0);
    assert_eq!(s.noop(), Ok(()));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_folder_selected_read_only_keeps_its_flags() {
    let mut case = case();
    let uid = case.own.seed_inbox(1)[0];
    let mut s = open();
    s.select("INBOX", true).unwrap();
    // Dovecot answers a STORE after EXAMINE with OK and changes nothing; the fake says NO. Neither is a lost
    // connection, and neither changes a flag.
    let answer = s.store_flags(&[uid], true, &["\\Flagged"]);
    assert!(answer.is_ok() || refused(answer), "{answer:?}");
    assert_eq!(case.own.flags("INBOX", uid), flags(&[]));
    assert_eq!(s.noop(), Ok(()));
}

// ── reading ──────────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn uids_are_searched_in_order_by_each_thing_a_sync_asks() {
    let mut case = case();
    let old = case.own.seed_at("INBOX", &message(1), &[], Some("20-Oct-2026 09:00:00 +0000"));
    let new = case.own.seed_at("INBOX", &message(2), &[], Some("01-Nov-2026 23:30:00 -0500"));
    let gone = case.own.seed_at("INBOX", &message(3), &["\\Deleted"], Some("03-Nov-2026 09:00:00 +0000"));
    let mut s = open();
    s.select("INBOX", true).unwrap();
    assert_eq!(s.search(Search::All), Ok(vec![old, new, gone]));
    assert_eq!(s.search(Search::Undeleted), Ok(vec![old, new]));
    assert_eq!(s.search(Search::Above(old)), Ok(vec![new, gone]));
    assert_eq!(s.search(Search::Below(gone)), Ok(vec![old, new]));
    assert_eq!(s.search(Search::Below(1)), Ok(vec![]));
    assert_eq!(s.search(Search::Uid(new)), Ok(vec![new]));
    assert_eq!(s.search(Search::Uid(gone + 7)), Ok(vec![]));
    // A message's day is the server's, which keeps time in UTC: 23:30 on the 1st at -0500 arrived on the 2nd.
    assert_eq!(s.search(Search::Since(days_from_civil(2026, 11, 2))), Ok(vec![new, gone]));
    assert_eq!(s.search(Search::Since(days_from_civil(2026, 11, 3))), Ok(vec![gone]));
    assert_eq!(s.search(Search::UndeletedFrom("s2@example.test")), Ok(vec![new]));
    // `UID n:*` always names the last message, even from above it (RFC 3501): the caller leaves it out.
    assert_eq!(s.search(Search::Above(gone)), Ok(vec![gone]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_message_is_found_by_its_message_id_quotes_and_all() {
    let mut case = case();
    let odd = r#"<quo"te\d@example.test>"#;
    let first = case.own.seed("INBOX", &message(1), &[]);
    let second = case.own.seed("INBOX", &message_with_id(2, odd), &[]);
    let again = case.own.seed("INBOX", &message(1), &["\\Deleted"]);
    let mut s = open();
    s.select("INBOX", true).unwrap();
    assert_eq!(by_message_id(&mut s, odd), Ok(Some(second)));
    assert_eq!(by_message_id(&mut s, "<m1@example.test>"), Ok(Some(again)), "the newest of two copies");
    assert_eq!(s.search(Search::UndeletedMessageId("<m1@example.test>")), Ok(vec![first]));
    assert_eq!(by_message_id(&mut s, "<nowhere@example.test>"), Ok(None));
    assert_eq!(by_message_id(&mut s, ""), Ok(None));
}

/// Many at once: each has the messages a search of its own finds, more of them than one command names, one twice in the
/// folder, one with quotes to escape, and none for one that isn't there or that no search can name.
#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn many_are_found_by_their_message_ids_as_each_alone_is() {
    let mut case = case();
    let odd = r#"<quo"te\d@example.test>"#;
    let mut there: Vec<u32> = (1..=43).map(|n| case.own.seed("INBOX", &message(n), &[])).collect();
    let second = case.own.seed("INBOX", &message_with_id(44, odd), &[]);
    let again = case.own.seed("INBOX", &message(1), &["\\Deleted"]);
    let ids: Vec<String> = (1..=43).map(|n| format!("<m{n}@example.test>")).collect();
    let mut asked: Vec<&str> = ids.iter().map(String::as_str).collect();
    asked.extend([odd, "<nowhere@example.test>", "", "<bro\r\nken@example.test>", "<m1@example.test>"]);
    let mut s = open();
    s.select("INBOX", true).unwrap();
    let mut wanted: BTreeMap<String, Vec<u32>> =
        ids.iter().cloned().zip(there.drain(..).map(|uid| vec![uid])).collect();
    wanted.insert(odd.to_owned(), vec![second]);
    assert_eq!(s.under_message_ids(&asked, true), Ok(wanted.clone()));
    wanted.get_mut("<m1@example.test>").unwrap().push(again);
    assert_eq!(s.under_message_ids(&asked, false), Ok(wanted));
    assert_eq!(s.under_message_ids(&["", "<nowhere@example.test>"], false), Ok(BTreeMap::new()));
    s.select("Archive", true).unwrap();
    assert_eq!(s.under_message_ids(&asked, false), Ok(BTreeMap::new()), "an empty folder");
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_message_id_holding_a_line_break_is_refused_before_it_is_sent() {
    let mut case = case();
    case.own.seed_inbox(1);
    let mut s = open();
    s.select("INBOX", false).unwrap();
    for broken in [
        "<m1@example.test>\r\nA1 DELETE INBOX",
        "<m1@example.test>\r\nA1 UID STORE 1:* +FLAGS (\\Deleted)",
        "<nul\0@example.test>",
    ] {
        assert_eq!(by_message_id(&mut s, broken), Err(ServerError::Refused("BadValue")));
    }
    assert_eq!(s.noop(), Ok(()));
    assert_eq!(case.own.holds("INBOX").into_values().collect::<Vec<_>>(), [("Message 1".to_owned(), flags(&[]))]);
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_body_is_the_message_as_stored_and_reading_it_leaves_it_unread() {
    let mut case = case();
    let uid = case.own.seed_inbox(1)[0];
    let mut s = open();
    for readonly in [true, false] {
        s.select("INBOX", readonly).unwrap();
        assert_eq!(s.body(uid), Ok(Some(message(1))));
        assert_eq!(read_flags(&mut s, uid), flags(&[]));
        assert_eq!(s.body(uid + 7), Ok(None), "no such message");
    }
    assert_eq!(case.own.flags("INBOX", uid), flags(&[]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn headers_come_in_uid_order_with_their_flags_and_only_the_fields_asked() {
    let mut case = case();
    let uids: Vec<u32> = (1..=3).map(|n| case.own.seed("INBOX", &message(n), &["\\Seen"])).collect();
    let mut s = open();
    s.select("INBOX", true).unwrap();
    let backwards: Vec<u32> = uids.iter().rev().copied().collect();
    let got = s.headers(&backwards, &["SUBJECT", "MESSAGE-ID"], false).unwrap();
    assert_eq!(got.iter().map(|h| h.uid).collect::<Vec<_>>(), uids);
    assert!(
        got.iter()
            .all(|h| h.flags.iter().any(|f| f == "\\Seen") && h.gmail_thread.is_none() && h.gmail_labels.is_none())
    );
    let second = String::from_utf8(got[1].raw.clone()).unwrap();
    let fields: BTreeSet<&str> = second.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(fields, BTreeSet::from(["Subject: Message 2", "Message-ID: <m2@example.test>"]));
    assert_eq!(s.headers(&[], &["SUBJECT"], false), Ok(vec![]));
    // A field's name that isn't an atom would be a command of its own: it never goes.
    assert_eq!(s.headers(&uids, &["SUBJECT)] UID STORE 1:* (\\Deleted"], false), Err(ServerError::Refused("BadValue")));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_first_syncs_fetches_bring_each_messages_opening_its_size_its_arrival_and_the_whole_of_it() {
    let mut case = case();
    let first = case.own.seed_at("INBOX", &message(1), &[], Some("01-Nov-2026 08:15:00 -0500"));
    let second = case.own.seed_at("INBOX", &message(2), &[], Some("02-Nov-2026 09:30:00 +0200"));
    let (whole, cut) = (message(1), message(2));
    let mut s = open();
    s.select("INBOX", true).unwrap();

    let openings = s.openings(&[first, second], 64).unwrap();
    assert_eq!(openings[&first].raw, whole[..64]);
    assert_eq!(openings[&second].size, Some(u32::try_from(cut.len()).unwrap()));
    assert!(!openings[&second].is_whole(64));
    let roomy = s.openings(&[first], 4096).unwrap();
    assert!(roomy[&first].raw == whole && roomy[&first].is_whole(4096), "one shorter than was asked comes whole");

    assert_eq!(
        s.heads(&[second, first], 32),
        Ok(BTreeMap::from([(first, whole[..32].to_vec()), (second, cut[..32].to_vec())]))
    );
    assert_eq!(s.bodies(&[first, second, second + 7]), Ok(BTreeMap::from([(first, whole), (second, cut)])));
    // When each arrived is the moment APPEND gave, whatever zone it was written in.
    let arrived = BTreeMap::from([(first, at(2026, 11, 1, 13, 15)), (second, at(2026, 11, 2, 7, 30))]);
    assert_eq!(s.arrivals(&[first, second]), Ok(arrived));
    assert_eq!(read_flags(&mut s, first), flags(&[]), "none of it marked a message read");
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_message_of_two_megabytes_goes_up_and_comes_back_whole() {
    let mut case = case();
    let mut raw = message(1);
    let line =
        [b"JVBERi0xLjQKJcfsj6IKNSAwIG9iago8PC9MZW5ndGggNiAwIFI+PgpzdHJlYW0KeJwr5HIK4TJQ".as_slice(), b"\r\n"].concat();
    while raw.len() < 2 << 20 {
        raw.extend_from_slice(&line);
    }
    let mut s = open();
    let uid = s.append("Drafts", &raw, &["\\Draft"], None).unwrap().unwrap();
    s.select("Drafts", true).unwrap();
    assert!(s.body(uid).unwrap().is_some_and(|body| body == raw));
    assert_eq!(s.openings(&[uid], 1024).unwrap()[&uid].size, Some(u32::try_from(raw.len()).unwrap()));
    assert_eq!(case.own.subjects("Drafts"), messages(&[1]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn uids_changed_since_names_only_what_changed() {
    let mut case = case();
    let uids = case.own.seed_inbox(2);
    let mut s = open();
    if !s.capabilities().iter().any(|c| c == "CONDSTORE") {
        // A server without it is asked nothing, and says no mod-sequence.
        assert_eq!(s.enable_condstore(), Ok(false));
        assert_eq!(s.select("INBOX", true).unwrap().highest_modseq, None);
        return;
    }
    assert_eq!(s.enable_condstore(), Ok(true));
    let mark = s.select("INBOX", true).unwrap().highest_modseq.unwrap();
    assert_eq!(s.search(Search::ChangedSince(mark)), Ok(vec![]));
    case.own.flag("INBOX", uids[1], "\\Flagged");
    assert!(s.select("INBOX", true).unwrap().highest_modseq.unwrap() > mark);
    assert_eq!(s.search(Search::ChangedSince(mark)), Ok(vec![uids[1]]));
    // A message that arrived since is one that changed.
    let arrived = case.own.seed("INBOX", &message(3), &[]);
    s.select("INBOX", true).unwrap();
    assert_eq!(s.search(Search::ChangedSince(mark)), Ok(vec![uids[1], arrived]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_new_folder_says_no_modseq_until_condstore_is_asked_for() {
    let mut case = case();
    // A folder no connection has asked a mod-sequence of. Dovecot keeps them from the first that does, and then says
    // one to every connection; the fake says one only to a connection that asked.
    case.own.create("Fresh");
    case.own.seed("Fresh", &message(1), &[]);
    let mut plain = open();
    assert_eq!(plain.select("Fresh", true).unwrap().highest_modseq, None);
    let mut asking = open();
    if !asking.capabilities().iter().any(|c| c == "CONDSTORE") {
        return;
    }
    assert_eq!(asking.enable_condstore(), Ok(true));
    assert!(asking.select("Fresh", true).unwrap().highest_modseq.is_some());
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_session_that_asked_for_condstore_reads_and_writes_as_any_other() {
    // A connection kept between jobs asks for CONDSTORE once and then does everything on it. From then on Dovecot
    // puts a mod-sequence in each FETCH that says a flag changed, asked for or not.
    let mut case = case();
    let uids = case.own.seed_inbox(3);
    let mut s = open();
    let asked = s.enable_condstore().unwrap();
    assert_eq!(asked, s.capabilities().iter().any(|c| c == "CONDSTORE"));
    s.select("INBOX", false).unwrap();
    assert_eq!(s.store_flags(&uids[..2], true, &["\\Seen", "\\Flagged"]), Ok(()));
    assert_eq!(s.store_flags(&uids[..1], false, &["\\Flagged"]), Ok(()));
    case.own.flag("INBOX", uids[2], "\\Answered"); // another client's change, which the next answer may carry
    assert_eq!(s.noop(), Ok(()));
    assert_eq!(read_flags(&mut s, uids[0]), flags(&["\\Seen"]));
    assert_eq!(read_flags(&mut s, uids[1]), flags(&["\\Flagged", "\\Seen"]));
    assert_eq!(read_flags(&mut s, uids[2]), flags(&["\\Answered"]));
    let got = s.headers(&uids, &["SUBJECT"], false).unwrap();
    assert_eq!(got.iter().map(|h| h.uid).collect::<Vec<_>>(), uids);
    assert_eq!(s.body(uids[2]), Ok(Some(message(3))));
    assert_eq!(s.openings(&uids, 16).map(|openings| openings.len()), Ok(3));
    assert_eq!(move_to(&mut s, &uids[..1], "Archive").map(drop), Ok(()));
    assert_eq!(move_by_copy(&mut s, &uids[1..2], "Archive").map(drop), Ok(()));
    assert_eq!(s.search(Search::All), Ok(vec![uids[2]]));
    assert_eq!(case.own.subjects("Archive"), messages(&[1, 2]));
}

// ── writing ──────────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn flags_are_added_and_removed() {
    let mut case = case();
    let uids = case.own.seed_inbox(2);
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert_eq!(s.store_flags(&uids, true, &["\\Flagged", "\\Seen"]), Ok(()));
    assert_eq!(s.store_flags(&uids[..1], false, &["\\Seen"]), Ok(()));
    assert_eq!(read_flags(&mut s, uids[0]), flags(&["\\Flagged"]));
    assert_eq!(read_flags(&mut s, uids[1]), flags(&["\\Flagged", "\\Seen"]));
    assert_eq!(case.own.flags("INBOX", uids[0]), flags(&["\\Flagged"]));
    assert_eq!(case.own.flags("INBOX", uids[1]), flags(&["\\Flagged", "\\Seen"]));
    assert_eq!(s.flags(&[]), Ok(BTreeMap::new()));
    // A flag that isn't an atom would close the list and start a command: it never goes.
    assert_eq!(s.store_flags(&uids, true, &["\\Seen) UID EXPUNGE 1:* ("]), Err(ServerError::Refused("BadValue")));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn several_move_in_one_command_and_the_rest_stay() {
    let mut case = case();
    let uids = case.own.seed_inbox(3);
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert_eq!(s.uid_move(&uids[..2], "Archive").map(drop), Ok(()));
    assert_eq!(case.own.subjects("INBOX"), messages(&[3]));
    assert_eq!(case.own.subjects("Archive"), messages(&[1, 2]));
    // And as a use case asks: by MOVE, since the server offers it.
    assert_eq!(move_to(&mut s, &uids[2..], "Trash").map(drop), Ok(()));
    assert_eq!(case.own.subjects("INBOX"), messages(&[]));
    assert_eq!(case.own.subjects("Trash"), messages(&[3]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_copy_leaves_the_originals_and_carries_their_flags() {
    let mut case = case();
    let marked = [flags(&["\\Flagged", "\\Seen"]), flags(&[]), flags(&["\\Deleted"])];
    let seeded = marked.iter().zip(1..).map(|(flags, n)| {
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        case.own.seed("INBOX", &message(n), &flags)
    });
    let uids: Vec<u32> = seeded.collect();
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert_eq!(s.copy(&uids, "Archive").map(drop), Ok(()));
    // Every flag goes with a copy, \Deleted among them: a copy of a message on its way out is on its way out too.
    let held =
        |own: &mut Own, folder: &str| own.holds(folder).into_values().map(|(_, flags)| flags).collect::<Vec<_>>();
    assert_eq!(held(&mut case.own, "INBOX"), marked);
    assert_eq!(held(&mut case.own, "Archive"), marked);
    assert_eq!(case.own.subjects("Archive"), messages(&[1, 2, 3]));
    // And with a move.
    assert_eq!(s.uid_move(&uids, "Trash").map(drop), Ok(()));
    assert_eq!(held(&mut case.own, "Trash"), marked);
    assert_eq!(case.own.subjects("INBOX"), messages(&[]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_move_by_copy_removes_those_uids_and_no_other() {
    let mut case = case();
    let uids = case.own.seed_inbox(2);
    let others = case.own.seed("INBOX", &message(3), &["\\Deleted"]); // another client's, not ours to expunge
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert_eq!(move_by_copy(&mut s, &uids, "Archive").map(drop), Ok(()));
    assert_eq!(case.own.holds("INBOX"), BTreeMap::from([(others, ("Message 3".to_owned(), flags(&["\\Deleted"])))]));
    let archived: Vec<_> = case.own.holds("Archive").into_values().collect();
    assert_eq!(archived, [("Message 1".to_owned(), flags(&[])), ("Message 2".to_owned(), flags(&[]))]);
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn an_expunge_removes_only_the_uids_named() {
    let mut case = case();
    let uids: Vec<u32> = (1..=3).map(|n| case.own.seed("INBOX", &message(n), &["\\Deleted"])).collect();
    let kept = case.own.seed("INBOX", &message(4), &[]);
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert_eq!(s.expunge(&[uids[1]]), Ok(()));
    assert_eq!(case.own.subjects("INBOX"), messages(&[1, 3, 4]));
    // One not flagged \Deleted stays, though it was named; and none named sends nothing.
    assert_eq!(s.expunge(&[kept]), Ok(()));
    assert_eq!(s.expunge(&[]), Ok(()));
    assert_eq!(case.own.subjects("INBOX"), messages(&[1, 3, 4]));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn an_append_lands_with_its_flags_and_date_and_says_its_uid() {
    let mut case = case();
    let mut s = open();
    let uid =
        s.append("Drafts", &message(1), &["\\Draft", "\\Seen"], Some("01-Nov-2026 08:15:00 -0500")).unwrap().unwrap();
    assert_eq!(
        case.own.holds("Drafts"),
        BTreeMap::from([(uid, ("Message 1".to_owned(), flags(&["\\Draft", "\\Seen"])))])
    );
    s.select("Drafts", true).unwrap();
    assert_eq!(s.arrivals(&[uid]), Ok(BTreeMap::from([(uid, at(2026, 11, 1, 13, 15))])));
    assert_eq!(s.body(uid), Ok(Some(message(1))));
    // A message whose lines end bare goes up with each ending a CRLF, as IMAP wants one.
    let bare = String::from_utf8(message(2)).unwrap().replace("\r\n", "\n");
    let second = s.append("Drafts", bare.as_bytes(), &[], None).unwrap().unwrap();
    assert_eq!(s.body(second), Ok(Some(message(2))));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_refused_command_is_a_refusal_and_the_session_goes_on() {
    let mut case = case();
    let uid = case.own.seed_inbox(1)[0];
    let mut s = open();
    s.select("INBOX", false).unwrap();
    assert!(refused(s.copy(&[uid], "Nowhere")));
    assert!(refused(s.uid_move(&[uid], "Nowhere")));
    assert!(refused(s.append("Nowhere", &message(2), &[], None)));
    assert!(matches!(s.status("Nowhere"), Err(e) if !ServerError::from(e).is_unreachable()));
    // A filing to a folder that isn't there fails before the original is touched, by MOVE or by copy.
    assert!(refused(move_to(&mut s, &[uid], "Nowhere")));
    assert!(refused(s.select("Nowhere", false)));
    assert_eq!(s.noop(), Ok(()));
    assert_eq!(case.own.holds("INBOX"), BTreeMap::from([(uid, ("Message 1".to_owned(), flags(&[])))]));
    assert_eq!(case.own.listed().len(), STANDARD.len(), "and nothing made a folder");
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn a_read_only_session_reads_but_writes_nothing() {
    let mut case = case();
    let uid = case.own.seed_inbox(1)[0];
    let mut s = ReadOnly(Box::new(open()));
    s.select("INBOX", false).unwrap();
    assert_eq!(s.body(uid), Ok(Some(message(1))));
    let read_only = Err(ServerError::Unreachable("ReadOnlyError"));
    assert_eq!(s.store_flags(&[uid], true, &["\\Seen"]), read_only);
    assert_eq!(s.uid_move(&[uid], "Archive").map(drop), read_only);
    assert_eq!(s.copy(&[uid], "Archive").map(drop), read_only);
    assert_eq!(s.expunge(&[uid]), read_only);
    assert_eq!(s.append("Drafts", &message(2), &[], None), Err(ServerError::Unreachable("ReadOnlyError")));
    s.logout();
    assert_eq!(case.own.holds("INBOX"), BTreeMap::from([(uid, ("Message 1".to_owned(), flags(&[])))]));
    assert_eq!((case.own.subjects("Archive"), case.own.subjects("Drafts")), (messages(&[]), messages(&[])));
}

// ── waiting for mail ─────────────────────────────────────────────────────────────────────────────────────────────────

/// IDLE on `session` for at most `wait`, on a thread of its own: the session back, and what its wait came to.
fn idling(mut session: Session, wait: Duration) -> std::thread::JoinHandle<(Session, Result<bool, Error>)> {
    std::thread::spawn(move || {
        let heard = session.idle(wait);
        (session, heard)
    })
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn idle_says_when_new_mail_arrives_and_leaves_idle() {
    let mut case = case();
    let mut s = open();
    s.select("INBOX", false).unwrap();
    let began = Instant::now();
    let waiting = idling(s, Duration::from_secs(30));
    std::thread::sleep(Duration::from_millis(500)); // long enough for the server to have said it idles
    case.own.seed_inbox(1);
    let (mut s, heard) = waiting.join().unwrap();
    assert_eq!(heard, Ok(true));
    assert!(began.elapsed() < Duration::from_secs(15), "it heard of the message, not of its time running out");
    // DONE went and its answer was read: the session takes a command next, and sees the message.
    assert_eq!(s.search(Search::All).map(|uids| uids.len()), Ok(1));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn idle_with_nothing_new_ends_when_its_time_is_up() {
    let _case = case();
    let mut s = open();
    s.select("INBOX", false).unwrap();
    let began = Instant::now();
    assert_eq!(s.idle(Duration::from_secs(2)), Ok(false));
    let took = began.elapsed();
    assert!(took >= Duration::from_millis(1900) && took < Duration::from_secs(10), "{took:?}");
    assert_eq!(s.noop(), Ok(()));
}

#[test]
#[ignore = "needs an IMAP server: `just test-dovecot` starts one"]
fn an_interrupt_ends_an_idle_at_once() {
    let _case = case();
    let mut s = open();
    s.select("INBOX", false).unwrap();
    let interrupter = s.interrupter().unwrap();
    let waiting = idling(s, Duration::from_secs(60));
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    interrupter.interrupt();
    let (mut s, heard) = waiting.join().unwrap();
    assert!(matches!(heard, Err(Error::Unreachable(_))), "{heard:?}");
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(matches!(s.noop(), Err(ServerError::Unreachable(_))), "the session is spent");
}
