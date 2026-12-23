//! The commands against a server that misbehaves: one that goes quiet, drops the connection part way through an
//! answer, refuses a command, says goodbye in the middle of one, or sends a message larger than most. The server is
//! scripted on a plain connection, the session made straight over it, as IDLE's tests make theirs.

#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mm_mailbox::command::ServerCopy;
use mm_mailbox::session::{KEEPS_ITS_MAIL, Landed, MailServer, NO_SUCH_FOLDER, Search, ServerError, move_to};
use mm_net::Lines;

use crate::session::{Connection, Session};
use crate::wire::Stream;

/// The connection's own time limit: how long a read waits for a server that says nothing.
const LIMIT: Duration = Duration::from_millis(400);

/// The server's side of the connection.
struct Peer {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Peer {
    /// The next line the client sent; empty once it has gone.
    fn heard(&mut self) -> String {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(_) => line.trim_end().to_owned(),
            Err(_) => String::new(),
        }
    }

    fn say(&mut self, line: &str) {
        self.send(format!("{line}\r\n").as_bytes());
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    /// Wait until the client has gone, so the connection outlives what the client waits for.
    fn until_gone(mut self) {
        while !self.heard().is_empty() {}
    }
}

/// A session logged in to a server that `script` plays, each read waiting at most `LIMIT`.
fn session(script: impl FnOnce(Peer) + Send + 'static) -> (Session, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let writer = tcp.try_clone().unwrap();
        script(Peer { reader: BufReader::new(tcp), writer });
    });
    let (tcp, line) = Arc::new(Lines::default()).connect("127.0.0.1", port, LIMIT).unwrap();
    (Session::on(Connection::new(Stream::Plain(tcp), line)), server)
}

/// A message of `size` bytes or a little more: a line of text and an attachment, base64 lines of 76.
fn message_of(size: usize) -> Vec<u8> {
    let mut raw = b"From: Lin <lin@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: Plans\r\n\
                    Message-ID: <plans@example.test>\r\nMIME-Version: 1.0\r\n\
                    Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n\
                    The plans are attached.\r\n--b\r\nContent-Type: application/pdf; name=plans.pdf\r\n\
                    Content-Transfer-Encoding: base64\r\n\r\n"
        .to_vec();
    let line =
        [b"JVBERi0xLjQKJcfsj6IKNSAwIG9iago8PC9MZW5ndGggNiAwIFI+PgpzdHJlYW0KeJwr5HIK4TJQ".as_slice(), b"\r\n"].concat();
    while raw.len() < size {
        raw.extend_from_slice(&line);
    }
    raw.extend_from_slice(b"--b--\r\n");
    raw
}

#[test]
fn a_message_with_a_25_mb_attachment_is_read_whole() {
    // 25 MB attached is about 34 MB once encoded, as Gmail lets it be sent.
    let raw = message_of(34 << 20);
    let sent = raw.clone();
    let (mut s, server) = session(move |mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        peer.send(format!("* 1 FETCH (UID 7 BODY[] {{{}}}\r\n", sent.len()).as_bytes());
        peer.send(&sent);
        peer.say(")");
        peer.say("MM1 OK done");
        peer.until_gone();
    });
    s.connection.wire.stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    assert_eq!(s.body(7).unwrap().map(|body| body.len()), Some(raw.len()));
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_literal_larger_than_any_message_a_server_takes_gives_the_connection_up_before_it_is_read() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        // Announced, and never sent: the client must not wait for it, nor make room for it.
        peer.say("* 1 FETCH (UID 7 BODY[] {4294967295}");
        peer.until_gone();
    });
    let began = Instant::now();
    assert_eq!(s.body(7), Err(ServerError::Unreachable("TlsOrProtocolError")));
    assert!(began.elapsed() < LIMIT, "it gave up at once, not after waiting for the bytes");
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_server_that_goes_quiet_mid_answer_fails_within_the_connections_limit() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        peer.say("* 1 FETCH (UID 7 BODY[] {100}");
        peer.send(b"From: Lin <lin@example.test>\r\n");
        // And then nothing, the connection still open.
        peer.until_gone();
    });
    let began = Instant::now();
    assert_eq!(s.body(7), Err(ServerError::Unreachable("Timeout")));
    assert!(began.elapsed() >= LIMIT && began.elapsed() < LIMIT * 10, "{:?}", began.elapsed());
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_server_that_goes_quiet_before_its_answer_fails_within_the_connections_limit() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID MOVE 3 \"Archive\"");
        peer.until_gone();
    });
    let began = Instant::now();
    assert_eq!(s.uid_move(&[3], "Archive"), Err(ServerError::Unreachable("Timeout")));
    assert!(began.elapsed() < LIMIT * 10);
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_connection_dropped_mid_fetch_is_lost_and_keeps_nothing_half_read() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        peer.say("* 1 FETCH (UID 7 BODY[] {100}");
        peer.send(b"From: Lin <lin@example.test>\r\n");
    });
    assert_eq!(s.body(7), Err(ServerError::Unreachable("ConnectionLost")));
    server.join().unwrap();
}

#[test]
fn a_connection_dropped_mid_batch_of_openings_keeps_nothing_of_the_batch() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 1,2 (UID RFC822.SIZE BODY.PEEK[]<0.65536>)");
        peer.say("* 1 FETCH (UID 1 RFC822.SIZE 5 BODY[]<0> {5}");
        peer.send(b"Hello)\r\n");
    });
    assert_eq!(s.openings(&[1, 2], 65536).err(), Some(ServerError::Unreachable("ConnectionLost")));
    server.join().unwrap();
}

#[test]
fn a_connection_dropped_mid_move_is_lost_not_refused() {
    // Lost, the move may or may not have happened: the command queue asks the server where the message is before it
    // tries again, where a refusal would give the message back.
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID MOVE 3 \"Archive\"");
        peer.say("* OK [COPYUID 7 3 9] moved");
    });
    assert_eq!(s.uid_move(&[3], "Archive"), Err(ServerError::Unreachable("ConnectionLost")));
    server.join().unwrap();
}

#[test]
fn a_bye_mid_command_is_the_connection_gone() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 SELECT \"INBOX\"");
        peer.say("* 3 EXISTS");
        peer.say("* BYE server shutting down");
        peer.until_gone();
    });
    assert_eq!(s.select("INBOX", false).err(), Some(ServerError::Unreachable("Abort")));
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_no_or_bad_is_a_refusal_and_the_session_takes_the_next_command() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 SELECT \"Plans\"");
        peer.say("MM1 NO [NONEXISTENT] no such mailbox");
        assert_eq!(peer.heard(), "MM2 UID STORE 3 +FLAGS (\\Seen)");
        peer.say("MM2 BAD no mailbox selected");
        assert_eq!(peer.heard(), "MM3 SELECT \"INBOX\"");
        peer.say("* 2 EXISTS");
        peer.say("* OK [UIDVALIDITY 9] ok");
        peer.say("MM3 OK [READ-WRITE] selected");
        assert_eq!(peer.heard(), "MM4 UID MOVE 3 \"Archive\"");
        peer.say("MM4 NO [TRYCREATE] no such mailbox");
    });
    assert_eq!(s.select("Plans", false).err(), Some(ServerError::Refused(NO_SUCH_FOLDER)), "the folder is gone");
    assert_eq!(s.store_flags(&[3], true, &["\\Seen"]), Err(ServerError::Refused("error")));
    let selected = s.select("INBOX", false).unwrap();
    assert_eq!((selected.exists, selected.uidvalidity), (2, Some(9)));
    assert_eq!(s.uid_move(&[3], "Archive"), Err(ServerError::Refused("error")));
    server.join().unwrap();
}

#[test]
fn only_a_select_whose_no_says_nonexistent_says_the_folder_is_gone() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 EXAMINE \"Plans\"");
        peer.say("MM1 NO [UNAVAILABLE] try again later");
        assert_eq!(peer.heard(), "MM2 EXAMINE \"Plans\"");
        peer.say("MM2 NO no such mailbox, or so it seems");
        assert_eq!(peer.heard(), "MM3 EXAMINE \"Plans\"");
        peer.say("MM3 NO [nonexistent] Unknown Mailbox");
        assert_eq!(peer.heard(), "MM4 EXAMINE \"Plans\"");
        peer.say("MM4 BAD [NONEXISTENTISH] not a code of RFC 5530's");
    });
    assert_eq!(s.select("Plans", true).err(), Some(ServerError::Refused("error")), "a NO for now");
    assert_eq!(s.select("Plans", true).err(), Some(ServerError::Refused("error")), "words alone say nothing");
    assert_eq!(s.select("Plans", true).err(), Some(ServerError::Refused(NO_SUCH_FOLDER)), "its code, in any case");
    assert_eq!(s.select("Plans", true).err(), Some(ServerError::Refused("error")), "another code");
    server.join().unwrap();
}

#[test]
fn a_message_another_client_expunged_is_no_body_and_a_neighbours_still_comes() {
    let (mut s, server) = session(|mut peer| {
        // Gone before the FETCH: a server answers OK with nothing for it, or NO.
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        peer.say("* 6 EXPUNGE");
        peer.say("MM1 OK nothing to fetch");
        assert_eq!(peer.heard(), "MM2 UID FETCH 8 (BODY.PEEK[])");
        peer.say("MM2 NO [EXPUNGEISSUED] some messages were expunged");
        assert_eq!(peer.heard(), "MM3 UID FETCH 1,2 (UID RFC822.SIZE BODY.PEEK[]<0.65536>)");
        peer.say("* 1 FETCH (UID 1 RFC822.SIZE 5 BODY[]<0> {5}");
        peer.send(b"Hello)\r\n");
        peer.say("MM3 NO Some messages could not be FETCHed (Failure)");
        // The one left out is asked for alone, and is still not there.
        assert_eq!(peer.heard(), "MM4 UID FETCH 2 (UID RFC822.SIZE BODY.PEEK[]<0.65536>)");
        peer.say("MM4 NO Some messages could not be FETCHed (Failure)");
    });
    assert_eq!(s.body(7), Ok(None));
    assert_eq!(s.body(8), Err(ServerError::Refused("error")));
    let openings = s.openings(&[1, 2], 65536).unwrap();
    assert_eq!(openings.keys().copied().collect::<Vec<_>>(), vec![1]);
    server.join().unwrap();
}

#[test]
fn a_header_line_of_a_megabyte_reads_whole_inside_its_literal() {
    let mut raw = b"From: Lin <lin@example.test>\r\nX-Long: ".to_vec();
    raw.extend(std::iter::repeat_n(b'a', 1 << 20));
    raw.extend_from_slice(b"\r\nSubject: Long\r\n\r\nShort.\r\n");
    let sent = raw.clone();
    let (mut s, server) = session(move |mut peer| {
        assert_eq!(peer.heard(), "MM1 UID FETCH 7 (BODY.PEEK[])");
        peer.send(format!("* 1 FETCH (UID 7 BODY[] {{{}}}\r\n", sent.len()).as_bytes());
        peer.send(&sent);
        peer.say(")");
        peer.say("MM1 OK done");
    });
    assert_eq!(s.body(7).unwrap(), Some(raw));
    server.join().unwrap();
}

#[test]
fn unselect_goes_only_where_offered_and_a_refusal_says_the_folder_is_still_selected() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UNSELECT");
        peer.say("MM1 OK [CLOSED] done");
        assert_eq!(peer.heard(), "MM2 UNSELECT");
        peer.say("MM2 BAD no mailbox selected");
        peer.until_gone();
    });
    // A server that doesn't offer it is sent nothing, and never a CLOSE in its place.
    assert_eq!(s.unselect(), Ok(false));
    s.connection.capabilities = vec!["IMAP4REV1".to_owned(), "UNSELECT".to_owned()];
    assert_eq!(s.unselect(), Ok(true));
    assert_eq!(s.unselect(), Ok(false));
    drop(s);
    server.join().unwrap();
}

#[test]
fn a_move_and_a_copy_say_where_each_copy_landed_as_copyuid_says() {
    // A MOVE says it in an untagged OK before its expunges (RFC 6851), a COPY in its tagged OK (RFC 4315); a server
    // that says nothing of it leaves the caller to ask the folder.
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID MOVE 3,5 \"Archive\"");
        peer.say("* OK [COPYUID 7 3,5 9:10] moved");
        peer.say("* 1 EXPUNGE");
        peer.say("* 1 EXPUNGE");
        peer.say("MM1 OK done");
        assert_eq!(peer.heard(), "MM2 UID COPY 4 \"Trash\"");
        peer.say("MM2 OK [COPYUID 8 4 21] copied");
        assert_eq!(peer.heard(), "MM3 UID MOVE 6 \"Archive\"");
        peer.say("MM3 OK done");
    });
    let moved = s.uid_move(&[3, 5], "Archive").unwrap();
    assert_eq!(moved, Landed { uidvalidity: Some(7), uids: vec![(3, 9), (5, 10)] });
    let archived = ServerCopy { folder: "Archive".to_owned(), uidvalidity: Some(7), uid: 10 };
    assert_eq!((moved.copy_of(5, "Archive"), moved.copy_of(4, "Archive")), (Some(archived), None));
    assert_eq!(s.copy(&[4], "Trash"), Ok(Landed { uidvalidity: Some(8), uids: vec![(4, 21)] }));
    assert_eq!(s.uid_move(&[6], "Archive"), Ok(Landed::default()));
    server.join().unwrap();
}

#[test]
fn a_syncs_search_leaves_out_what_is_flagged_deleted() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 UID SEARCH UNDELETED UID 41:*");
        peer.say("* SEARCH 41 43");
        peer.say("MM1 OK done");
        assert_eq!(peer.heard(), "MM2 UID SEARCH UNDELETED UID 1:39");
        peer.say("* SEARCH 2");
        peer.say("MM2 OK done");
    });
    assert_eq!(s.search(Search::UndeletedAbove(40)), Ok(vec![41, 43]));
    assert_eq!(s.search(Search::UndeletedBelow(40)), Ok(vec![2]));
    assert_eq!(s.search(Search::UndeletedBelow(1)), Ok(vec![]), "none below 1, and nothing asked");
    server.join().unwrap();
}

#[test]
fn a_message_the_servers_search_misses_is_found_among_the_folders_newest_by_its_own_message_id() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 SELECT \"Archive\"");
        peer.say("* 250 EXISTS");
        peer.say("MM1 OK done");
        for (tag, only) in [("MM2", ""), ("MM4", "UNDELETED ")] {
            assert_eq!(peer.heard(), format!("{tag} UID SEARCH {only}HEADER Message-ID \"<two@example.test>\""));
            peer.say("* SEARCH");
            peer.say(&format!("{tag} OK done"));
            let asked = peer.heard();
            let (tag, rest) = asked.split_once(' ').unwrap();
            assert_eq!(rest, "FETCH 151:* (UID FLAGS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])");
            let sent = [
                ("UID 8 FLAGS (\\Deleted)", "Message-Id: <two@example.test>\r\n\r\n"),
                ("UID 9 FLAGS ()", "Message-ID:\r\n <two@example.test>\r\n\r\n"),
                ("UID 10 FLAGS ()", "Message-ID: <not-two@example.test>\r\n\r\n"),
                ("UID 11 FLAGS ()", "\r\n"),
            ];
            for (n, (items, header)) in sent.iter().enumerate() {
                let (seq, size) = (n + 151, header.len());
                peer.say(&format!("* {seq} FETCH ({items} BODY[HEADER.FIELDS (MESSAGE-ID)] {{{size}}}\r\n{header})"));
            }
            peer.say(&format!("{tag} NO some messages could not be fetched"));
        }
    });
    s.select("Archive", false).unwrap();
    assert_eq!(s.search(Search::MessageId("<two@example.test>")), Ok(vec![8, 9]));
    assert_eq!(s.search(Search::UndeletedMessageId("<two@example.test>")), Ok(vec![9]));
    server.join().unwrap();
}

#[test]
fn a_message_the_search_finds_or_an_empty_folder_asks_for_nothing_more() {
    let (mut s, server) = session(|mut peer| {
        assert_eq!(peer.heard(), "MM1 SELECT \"Archive\"");
        peer.say("* 2 EXISTS");
        peer.say("MM1 OK done");
        assert_eq!(peer.heard(), "MM2 UID SEARCH HEADER Message-ID \"<one@example.test>\"");
        peer.say("* SEARCH 4");
        peer.say("MM2 OK done");
        assert_eq!(peer.heard(), "MM3 SELECT \"Trash\"");
        peer.say("* 0 EXISTS");
        peer.say("MM3 OK done");
        assert_eq!(peer.heard(), "MM4 UID SEARCH HEADER Message-ID \"<one@example.test>\"");
        peer.say("* SEARCH");
        peer.say("MM4 OK done");
    });
    s.select("Archive", false).unwrap();
    assert_eq!(s.search(Search::MessageId("<one@example.test>")), Ok(vec![4]));
    s.select("Trash", false).unwrap();
    assert_eq!(s.search(Search::MessageId("<one@example.test>")), Ok(vec![]));
    server.join().unwrap();
}

/// A folder a person may only read is said to be so as it is selected, one way or the other. No COPY is asked of it.
#[test]
fn a_folder_that_lets_no_message_go_is_asked_for_no_copy() {
    for (flags, done, lets_go) in [
        (Some("(\\Seen \\Deleted \\*)"), "[READ-WRITE] done", true),
        (None, "done", true),
        (Some("()"), "done", false),
        (Some("(\\Seen \\Flagged)"), "[READ-WRITE] done", false),
        (None, "[READ-ONLY] done", false),
    ] {
        let (mut s, server) = session(move |mut peer| {
            assert_eq!(peer.heard(), "MM1 SELECT \"Shared\"");
            if let Some(flags) = flags {
                peer.say(&format!("* OK [PERMANENTFLAGS {flags}] ok"));
            }
            peer.say(&format!("MM1 OK {done}"));
            let next = peer.heard();
            assert_eq!(next, if lets_go { "MM2 UID COPY 7 \"Archive\"" } else { "" });
        });
        s.select("Shared", false).unwrap();
        assert_eq!(s.lets_go(), lets_go, "{flags:?} {done}");
        assert_eq!(move_to(&mut s, &[7], "Archive") == Err(KEEPS_ITS_MAIL), !lets_go);
        drop(s);
        server.join().unwrap();
    }
}
