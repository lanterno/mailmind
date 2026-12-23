//! A login with a token (`Server::authenticate`), against a server on loopback that plays a script over TLS: it greets
//! with the capabilities a case gives, then answers each line it reads with the case's next reply, and closes the
//! connection where the reply is `None`. What it read is kept, so a case sees the bytes the server was sent.
//!
//! The expected initial responses are the base64 of the SASL messages, worked out apart from the code: OAUTHBEARER's
//! `n,a=<user>,\x01auth=Bearer <token>\x01\x01` and XOAUTH2's `user=<user>\x01auth=Bearer <token>\x01\x01`. Stalwart's
//! own answers are s01's and s19's tests, against the real server.

#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use mm_imap::{Bearer, Endpoint, Error, Server};
use mm_kernel::seams::{Outside, Secret, Tripped};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

const USER: &str = "ada@example.test";
const TOKEN: &str = "tok-ada";
/// `n,a=ada@example.test,\x01auth=Bearer tok-ada\x01\x01`, base64'd.
const OAUTHBEARER: &str = "bixhPWFkYUBleGFtcGxlLnRlc3QsAWF1dGg9QmVhcmVyIHRvay1hZGEBAQ==";
/// `user=ada@example.test\x01auth=Bearer tok-ada\x01\x01`, base64'd.
const XOAUTH2: &str = "dXNlcj1hZGFAZXhhbXBsZS50ZXN0AWF1dGg9QmVhcmVyIHRvay1hZGEBAQ==";
/// RFC 7628's error challenge: `{"status":"invalid_token"}`, base64'd.
const CHALLENGE: &str = "+ eyJzdGF0dXMiOiJpbnZhbGlkX3Rva2VuIn0=\r\n";
const BOTH: &str = "IMAP4rev1 SASL-IR AUTH=PLAIN AUTH=OAUTHBEARER AUTH=XOAUTH2";
/// A reply that resets the connection: the server waits for the client's next line and closes with it unread, which
/// the kernel answers with a reset rather than a close.
const RESET: &str = "reset";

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

/// A server for one connection that greets with `capabilities` and answers the lines it reads with `replies` in
/// turn, each a whole response (lines ending CRLF), or `None` to close the connection with nothing said (`RESET` to
/// reset it). Once the
/// replies are spent it waits for the client to go. It hands back the lines it read.
struct Scripted {
    port: u16,
    server: JoinHandle<()>,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Scripted {
    fn start(capabilities: &str, replies: &[Option<&str>]) -> Scripted {
        let replies: Vec<Option<String>> = replies.iter().map(|r| r.map(str::to_owned)).collect();
        let key = KeyPair::generate().unwrap();
        let cert = CertificateParams::new(&["127.0.0.1".to_owned()]).unwrap().self_signed(&key).unwrap();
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
        let port = listener.local_addr().unwrap().port();
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let kept = heard.clone();
        let greeting = format!("* OK [CAPABILITY {capabilities}] ready\r\n");
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut io = BufReader::new(StreamOwned::new(ServerConnection::new(config).unwrap(), tcp));
            let say = |io: &mut BufReader<StreamOwned<ServerConnection, std::net::TcpStream>>, said: &str| {
                let stream = io.get_mut();
                stream.write_all(said.as_bytes()).and_then(|()| stream.flush())
            };
            if say(&mut io, &greeting).is_err() {
                return;
            }
            for reply in replies {
                if reply.as_deref() == Some(RESET) {
                    let _ = io.get_ref().sock.peek(&mut [0u8; 1]);
                    return;
                }
                let mut line = Vec::new();
                if io.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
                    return;
                }
                kept.lock().unwrap().push(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_owned());
                match reply {
                    Some(reply) => {
                        if say(&mut io, &reply).is_err() {
                            return;
                        }
                    }
                    // Gone without a word, as Stalwart goes from an account that is disabled or deleted.
                    None => return,
                }
            }
            let mut rest = Vec::new();
            while io.read_until(b'\n', &mut rest).unwrap_or(0) > 0 {
                rest.clear();
            }
        });
        Scripted { port, server, heard }
    }

    fn connect(&self) -> Server {
        let at = Endpoint { host: "127.0.0.1", port: self.port, starttls: false, loopback: true };
        Server::connect(&Loopback, at, Duration::from_secs(10), &Arc::default()).unwrap()
    }

    /// Log in with `token` as `user`, and what the server read on the way.
    fn authenticate(self, user: &str, token: &str) -> (Result<Vec<String>, Error>, Vec<String>) {
        let went = self.connect().authenticate(user, &Secret::new(token.to_owned())).map(|s| s.capabilities().to_vec());
        // The session (or the server) is dropped here, so the script's wait for the client ends.
        self.server.join().unwrap();
        let heard = self.heard.lock().unwrap().clone();
        (went, heard)
    }
}

#[test]
fn a_token_goes_on_authenticates_own_line_where_the_server_offers_sasl_ir_by_oauthbearer_first() {
    let server = Scripted::start(BOTH, &[Some("MM1 OK [CAPABILITY IMAP4rev1 IDLE MOVE] signed in\r\n")]);
    assert_eq!(server.connect_bearer(), Some(Bearer::OAuthBearer));
    let server = Scripted::start(BOTH, &[Some("MM1 OK [CAPABILITY IMAP4rev1 IDLE MOVE] signed in\r\n")]);
    let (went, heard) = server.authenticate(USER, TOKEN);
    assert_eq!(went.unwrap(), ["IMAP4REV1", "IDLE", "MOVE"]);
    assert_eq!(heard, [format!("MM1 AUTHENTICATE OAUTHBEARER {OAUTHBEARER}")]);
}

#[test]
fn xoauth2_is_used_where_it_is_all_the_server_offers() {
    let server = Scripted::start("IMAP4rev1 SASL-IR AUTH=XOAUTH2", &[Some("MM1 OK [CAPABILITY IMAP4rev1] in\r\n")]);
    let (went, heard) = server.authenticate(USER, TOKEN);
    assert!(went.is_ok());
    assert_eq!(heard, [format!("MM1 AUTHENTICATE XOAUTH2 {XOAUTH2}")]);
}

#[test]
fn without_sasl_ir_the_token_goes_once_the_server_asks_for_it() {
    for (capabilities, mechanism, response) in
        [("IMAP4rev1 AUTH=OAUTHBEARER", "OAUTHBEARER", OAUTHBEARER), ("IMAP4rev1 AUTH=XOAUTH2", "XOAUTH2", XOAUTH2)]
    {
        let server =
            Scripted::start(capabilities, &[Some("+ \r\n"), Some("MM1 OK [CAPABILITY IMAP4rev1 IDLE] in\r\n")]);
        let (went, heard) = server.authenticate(USER, TOKEN);
        assert_eq!(went.unwrap(), ["IMAP4REV1", "IDLE"], "{mechanism}");
        assert_eq!(heard, [format!("MM1 AUTHENTICATE {mechanism}"), response.to_owned()]);
    }
}

#[test]
fn capabilities_are_asked_for_where_the_ok_lists_none() {
    let server =
        Scripted::start(BOTH, &[Some("MM1 OK signed in\r\n"), Some("* CAPABILITY IMAP4rev1 MOVE\r\nMM2 OK done\r\n")]);
    let (went, heard) = server.authenticate(USER, TOKEN);
    assert_eq!(went.unwrap(), ["IMAP4REV1", "MOVE"]);
    assert_eq!(heard[1], "MM2 CAPABILITY");
}

#[test]
fn an_error_challenge_is_answered_with_the_mechanisms_dummy_and_the_no_is_a_refused_token() {
    for (capabilities, dummy) in [(BOTH, "AQ=="), ("IMAP4rev1 SASL-IR AUTH=XOAUTH2", "")] {
        let server = Scripted::start(
            capabilities,
            &[Some(CHALLENGE), Some("MM1 NO [AUTHENTICATIONFAILED] Authentication failed\r\n")],
        );
        let (went, heard) = server.authenticate(USER, TOKEN);
        assert_eq!(went, Err(Error::Unreachable("LoginTokenRefused")), "{capabilities}");
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[1], dummy, "{capabilities}");
    }
}

#[test]
fn a_no_straight_away_is_a_refused_token_unless_the_server_says_it_cant_for_now() {
    for (said, class) in [
        ("MM1 NO [AUTHENTICATIONFAILED] Authentication failed\r\n", "LoginTokenRefused"),
        ("MM1 BAD what\r\n", "LoginTokenRefused"),
        ("MM1 NO [UNAVAILABLE] try later\r\n", "LoginUnavailable"),
    ] {
        let (went, _) = Scripted::start(BOTH, &[Some(said)]).authenticate(USER, TOKEN);
        assert_eq!(went, Err(Error::Unreachable(class)), "{said:?}");
    }
}

#[test]
fn the_server_closing_the_connection_after_authenticate_is_a_refused_token() {
    let (went, heard) = Scripted::start(BOTH, &[None]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Unreachable("LoginTokenRefused")));
    assert_eq!(heard.len(), 1);
    // And where it closes after the error challenge rather than saying NO.
    let (went, _) = Scripted::start(BOTH, &[Some(CHALLENGE), None]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Unreachable("LoginTokenRefused")));
}

#[test]
fn a_connection_lost_otherwise_is_lost_and_no_word_on_the_token() {
    // Closed before the server asked for the token, which was never sent.
    let (went, heard) = Scripted::start("IMAP4rev1 AUTH=OAUTHBEARER", &[None]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Unreachable("ConnectionLost")));
    assert_eq!(heard, ["MM1 AUTHENTICATE OAUTHBEARER"]);
    // Reset, as a restart or a proxy between does, rather than closed.
    let (went, heard) = Scripted::start(BOTH, &[Some(RESET)]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Unreachable("ConnectionLost")));
    assert!(heard.is_empty());
}

#[test]
fn a_third_challenge_is_a_protocol_error() {
    let (went, _) = Scripted::start(BOTH, &[Some(CHALLENGE), Some("+ again\r\n")]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Unreachable("ProtocolError")));
}

#[test]
fn a_server_that_takes_no_token_is_refused_before_anything_is_sent() {
    let server = Scripted::start("IMAP4rev1 SASL-IR AUTH=PLAIN", &[]);
    assert_eq!(server.connect_bearer(), None);
    let (went, heard) = Scripted::start("IMAP4rev1 SASL-IR AUTH=PLAIN", &[]).authenticate(USER, TOKEN);
    assert_eq!(went, Err(Error::Refused("NoTokenLogin")));
    assert!(heard.is_empty());
}

#[test]
fn a_user_or_token_that_would_break_the_line_or_the_sasl_message_is_never_sent() {
    for (user, token) in [
        (USER, "tok\r\nMM2 DELETE INBOX"),
        (USER, "tok\nx"),
        (USER, "tok\0"),
        (USER, "tok\x01auth=Bearer other"),
        (USER, ""),
        ("ada@example.test\r\n", TOKEN),
        ("ada\x01@example.test", TOKEN),
        ("", TOKEN),
    ] {
        let (went, heard) = Scripted::start(BOTH, &[]).authenticate(user, token);
        assert_eq!(went, Err(Error::Refused("Unsendable")), "{user:?} {token:?}");
        assert!(heard.is_empty(), "{user:?} {token:?}");
    }
}

#[test]
fn a_comma_or_equals_sign_in_the_user_is_escaped_in_oauthbearers_header() {
    let server = Scripted::start(BOTH, &[Some("MM1 OK [CAPABILITY IMAP4rev1] in\r\n")]);
    let (went, heard) = server.authenticate("a,b=c@example.test", TOKEN);
    assert!(went.is_ok());
    assert_eq!(
        heard,
        ["MM1 AUTHENTICATE OAUTHBEARER bixhPWE9MkNiPTNEY0BleGFtcGxlLnRlc3QsAWF1dGg9QmVhcmVyIHRvay1hZGEBAQ=="]
    );
}

impl Scripted {
    /// The mechanism the server's greeting offers a token by, on a connection then dropped.
    fn connect_bearer(self) -> Option<Bearer> {
        let bearer = self.connect().bearer();
        self.server.join().unwrap();
        bearer
    }
}
