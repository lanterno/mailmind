//! #33, stated as intended: where building a message for sending stopped matching the Python app's bytes, and why what
//! it does is right for whoever gets the message.

#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use mm_compose::builder::build_message;
use mm_compose::spec::{Attachment, Draws, MessageSpec, Minting};
use mm_kernel::seams::Moment;

#[derive(Debug)]
struct Counting(Mutex<u64>);

impl Draws for Counting {
    fn number(&self) -> u64 {
        let mut n = self.0.lock().unwrap();
        *n += 0x0101_0101_0101_0101;
        *n
    }
}

fn built(spec: &MessageSpec) -> String {
    let draws = Counting(Mutex::new(0));
    let built = build_message(spec, false, Minting { now: Moment::from_micros(0), pid: 1, draws: &draws }).unwrap();
    String::from_utf8(built.raw).unwrap()
}

fn to_lin(subject: &str) -> MessageSpec {
    MessageSpec {
        account: "ada@example.test".to_owned(),
        account_name: "Ada".to_owned(),
        to: vec!["lin@example.test".to_owned()],
        subject: subject.to_owned(),
        text: "Hi".to_owned(),
        ..MessageSpec::default()
    }
}

fn subject_line(raw: &str) -> &str {
    raw.split("\r\n").find(|line| line.starts_with("Subject:")).unwrap()
}

/// An attached email is written again, not copied: a `message/rfc822` part can't be base64 (RFC 2046), so its line
/// ends must be CRLF and its lines short enough to travel. What is promised is that it arrives whole: every header
/// with its words, in its order, and the body byte for byte, with only the line ends made CRLF and a header line
/// longer than 78 columns folded again, which unfolding takes back. Matching the bytes Python's generator made of
/// the same message, quirk for quirk, is not promised: a Date folded again keeps its own words, and bytes that
/// aren't ASCII in a header stay as they came (`builder::rfc822`).
#[test]
fn an_attached_email_goes_out_whole_its_line_ends_crlf_and_a_long_header_folded_again() {
    let long = "word ".repeat(30);
    let inner = format!(
        "From: Bo <bo@example.test>\nSubject: {}\nX-Note: caf\u{e9}\n\nThe forwarded text.\n caf\u{e9}, indented.\n",
        long.trim_end()
    );
    let mut forward = to_lin("Fwd");
    forward.attachments = vec![Attachment {
        filename: "Inner.eml".to_owned(),
        content_type: "message/rfc822".to_owned(),
        data: inner.clone().into_bytes(),
        params: Vec::new(),
        cid: None,
    }];
    let raw = built(&forward);
    let (head, rest) = raw.split_once("Content-Type: message/rfc822\r\n").unwrap();
    assert!(head.ends_with("==\r\n"), "the part starts at a boundary");
    // As it is: never base64 or quoted-printable.
    let (part_head, attached) = rest.split_once("\r\n\r\n").unwrap();
    assert!(part_head.contains("Content-Transfer-Encoding: 8bit"), "{part_head}");
    let (attached, _) = attached.split_once("\r\n--==").unwrap();
    assert!(attached.split("\r\n").all(|line| line.chars().count() <= 78), "{attached}");
    // Unfolded, it is the message that was attached, its line ends CRLF. The body's indented line isn't a fold.
    let (headers, body) = attached.split_once("\r\n\r\n").unwrap();
    let (was_headers, was_body) = inner.split_once("\n\n").unwrap();
    assert_eq!(headers.replace("\r\n ", " "), was_headers.replace('\n', "\r\n"));
    assert_eq!(body, was_body.replace('\n', "\r\n"));
}

/// A person who types an RFC 2047 encoded word into a subject (nobody does: it comes of pasting a raw header) gets it
/// read as their mail program would show it when its charset is UTF-8, ASCII or Latin-1, and written as any subject
/// is. One in another charset goes out as it was typed, which is an encoded word still: the program that gets the
/// message decodes it, and shows the same text. Either way the reader sees what was meant, so the tables for every
/// other charset aren't carried for it.
#[test]
fn an_encoded_word_typed_into_a_subject_reads_the_same_to_whoever_gets_the_message() {
    let typed = subject_line(&built(&to_lin("caf\u{e9}"))).to_owned();
    assert_eq!(typed, "Subject: =?utf-8?q?caf=C3=A9?=");
    for word in ["=?utf-8?q?caf=C3=A9?=", "=?UTF-8?Q?caf=C3=A9?=", "=?iso-8859-1?q?caf=E9?="] {
        assert_eq!(subject_line(&built(&to_lin(word))), typed, "{word}");
    }
    assert_eq!(subject_line(&built(&to_lin("=?us-ascii?q?cafe?="))), "Subject: cafe");
    for word in ["=?windows-1252?q?caf=E9?=", "=?koi8-r?b?8NLJ18XU?="] {
        assert_eq!(subject_line(&built(&to_lin(word))), format!("Subject: {word}"), "{word}");
    }
}
