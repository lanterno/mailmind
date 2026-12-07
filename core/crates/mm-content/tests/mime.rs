//! Reading a raw message (`parse`, `extract_part` and `inline_parts`): its text and its HTML, the parts it offers by
//! their numbers, and the headers the reader shows.

use std::borrow::Cow;

use mm_content::mime::{Attachment, Inline, extract_part, inline_parts, parse};

const HEAD: &str = "From: Ada Lin <ada@example.test>\r\nTo: bo@example.test\r\nSubject: Swatches\r\n\
                    Date: Mon, 2 Nov 2026 12:00:00 +0000\r\nMIME-Version: 1.0\r\n";

fn message(rest: &str) -> Vec<u8> {
    [HEAD.as_bytes(), rest.as_bytes()].concat()
}

fn file(part_id: u32, filename: &str, content_type: &str, size: usize) -> Attachment {
    Attachment {
        part_id,
        filename: filename.to_owned(),
        content_type: content_type.to_owned(),
        size,
        content_id: None,
        is_inline: false,
        travels: true,
    }
}

fn picture(part_id: u32, filename: &str, content_type: &str, size: usize, content_id: &str) -> Attachment {
    Attachment {
        part_id,
        filename: filename.to_owned(),
        content_type: content_type.to_owned(),
        size,
        content_id: Some(content_id.to_owned()),
        is_inline: true,
        travels: false,
    }
}

fn part(raw: &[u8], part_id: u32) -> Option<(Vec<u8>, String)> {
    extract_part(raw, part_id).map(|(data, content_type)| (data.into_owned(), content_type))
}

fn text(raw: &[u8]) -> Option<String> {
    parse(raw).text.map(Cow::into_owned)
}

// -- the body and the headers --------------------------------------------------------------------------------------

#[test]
fn a_plain_message_is_its_text_and_headers() {
    let raw = message(
        "Cc: \"Lin, Bo\" <bo@example.test>, Team: a@example.test, b@example.test;\r\n\
         Reply-To: Desk <desk@example.test>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello there\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!(parsed.text.as_deref(), Some("Hello there\r\n"));
    assert_eq!(parsed.html, None);
    assert!(parsed.attachments.is_empty());
    assert_eq!(parsed.to, "bo@example.test");
    assert_eq!(parsed.cc, "\"Lin, Bo\" <bo@example.test>, Team: a@example.test, b@example.test;");
    assert_eq!(parsed.reply_to, "desk@example.test");
    assert_eq!(parsed.date, "Mon, 02 Nov 2026 12:00:00 +0000");
    assert_eq!(part(&raw, 1), Some((b"Hello there\r\n".to_vec(), "text/plain".to_owned())));
    assert_eq!(part(&raw, 2), None);
}

#[test]
fn text_that_needs_no_decoding_is_lent_from_the_message_not_copied() {
    let raw = message("Content-Type: text/plain\r\n\r\nHello there\r\n");
    assert!(matches!(parse(&raw).text, Some(Cow::Borrowed(_))));
    assert!(matches!(extract_part(&raw, 1), Some((Cow::Borrowed(_), _))));
}

#[test]
fn an_alternative_gives_its_text_and_its_html() {
    let raw = message(
        "Content-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nplain\r\n\
         --b\r\nContent-Type: text/html\r\n\r\n<p>html</p>\r\n--b--\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!(parsed.text.as_deref(), Some("plain"));
    assert_eq!(parsed.html.as_deref(), Some("<p>html</p>"));
    assert_eq!(part(&raw, 2), Some((b"<p>html</p>".to_vec(), "text/html".to_owned())));
}

#[test]
fn the_first_text_and_the_first_html_are_the_body() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nfirst\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\nsecond\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>1</p>\r\n\
         --b\r\nContent-Type: text/html\r\n\r\n<p>2</p>\r\n--b--\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!((parsed.text.as_deref(), parsed.html.as_deref()), (Some("first"), Some("<p>1</p>")));
}

#[test]
fn a_message_with_no_header_block_is_its_text() {
    let parsed = parse(b"just some words");
    assert_eq!(parsed.text.as_deref(), Some("just some words"));
    assert_eq!((parsed.to.as_str(), parsed.date.as_str()), ("", ""));
    assert_eq!(part(b"just some words", 1), Some((b"just some words".to_vec(), "text/plain".to_owned())));
    assert_eq!(parse(b"").text.as_deref(), Some(""));
}

// -- parts and their numbers ---------------------------------------------------------------------------------------

#[test]
fn an_attachment_is_numbered_among_the_leaves_and_decoded() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n\
         --b\r\nContent-Type: application/pdf; name=\"swatch.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"swatch.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n\
         JVBERi0xLjQK\r\n--b--\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!(parsed.text.as_deref(), Some("see attached"));
    assert_eq!(parsed.attachments, vec![file(2, "swatch.pdf", "application/pdf", 9)]);
    assert_eq!(part(&raw, 2), Some((b"%PDF-1.4\n".to_vec(), "application/pdf".to_owned())));
    assert_eq!(part(&raw, 3), None);
    assert_eq!(part(&raw, 0), None);
}

#[test]
fn a_picture_the_text_shows_by_its_content_id_stays_with_the_text() {
    let raw = message(
        "Content-Type: multipart/related; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n\
         <img src=\"cid:pic1@example.test\">\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <pic1@example.test>\r\n\
         Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--b--\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!(parsed.attachments, vec![picture(2, "inline-2", "image/png", 8, "pic1@example.test")]);
    assert_eq!(
        inline_parts(&raw),
        vec![Inline {
            content_id: "pic1@example.test".to_owned(),
            content_type: "image/png".to_owned(),
            data: Cow::Borrowed(b"\x89PNG\r\n\x1a\n"),
        }]
    );
}

#[test]
fn a_content_id_given_twice_shows_the_later_part_in_the_first_place() {
    let raw = message(
        "Content-Type: multipart/related; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<img src=cid:p>\r\n\
         --b\r\nContent-Type: image/png\r\nContent-ID: <p>\r\n\r\nfirst\r\n--b\r\nContent-Type: image/gif\r\n\
         Content-ID: <q>\r\n\r\nother\r\n--b\r\nContent-Type: image/jpeg\r\nContent-ID: <p>\r\n\r\nsecond\r\n--b--\r\n",
    );
    let found: Vec<_> =
        inline_parts(&raw).into_iter().map(|inline| (inline.content_id, inline.content_type, inline.data)).collect();
    assert_eq!(
        found,
        vec![
            ("p".to_owned(), "image/jpeg".to_owned(), Cow::Borrowed(&b"second"[..])),
            ("q".to_owned(), "image/gif".to_owned(), Cow::Borrowed(&b"other"[..])),
        ]
    );
    assert_eq!(parse(&raw).attachments.len(), 3);
}

#[test]
fn a_named_picture_marked_inline_stays_and_one_not_marked_travels() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nx\r\n--b\r\n\
         Content-Type: image/png\r\nContent-Disposition: inline; filename=pic.png\r\nContent-ID: <pic>\r\n\r\nPNG\r\n\
         --b\r\nContent-Type: image/png; name=named.png\r\n\r\nPNG\r\n--b--\r\n",
    );
    assert_eq!(
        parse(&raw).attachments,
        vec![picture(2, "pic.png", "image/png", 3, "pic"), file(3, "named.png", "image/png", 3)]
    );
}

#[test]
fn an_unnamed_invite_is_listed_as_invite_ics() {
    let raw = message(
        "Content-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\ninvite\r\n\
         --b\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b--\r\n",
    );
    let invite = Attachment { is_inline: true, travels: false, ..file(2, "invite.ics", "text/calendar", 30) };
    assert_eq!(parse(&raw).attachments, vec![invite]);
}

#[test]
fn an_attached_email_is_one_leaf_and_comes_as_it_was_sent() {
    // Its size is as it was sent, CRLF line ends and all: 56 bytes.
    let inner = "From: Bo <bo@example.test>\r\nSubject: Inner\r\n\r\ninner text";
    let raw = message(&format!(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nfyi\r\n--b\r\n\
         Content-Type: message/rfc822\r\n\r\n{inner}\r\n--b\r\nContent-Type: text/plain\r\n\r\nafter\r\n--b--\r\n"
    ));
    let parsed = parse(&raw);
    assert_eq!(parsed.attachments, vec![file(2, "message.eml", "message/rfc822", 56)]);
    assert_eq!(part(&raw, 2), Some((inner.as_bytes().to_vec(), "message/rfc822".to_owned())));
    assert_eq!(part(&raw, 3), Some((b"after".to_vec(), "text/plain".to_owned())));
}

#[test]
fn a_digest_holds_emails() {
    let raw = message(
        "Content-Type: multipart/digest; boundary=d\r\n\r\n--d\r\n\r\nFrom: a@example.test\r\nSubject: one\r\n\r\n\
         first\r\n--d--\r\n",
    );
    assert_eq!(parse(&raw).attachments, vec![file(1, "message.eml", "message/rfc822", 43)]);
}

#[test]
fn a_type_that_wont_read_is_text_plain_and_one_cut_short_stays_as_written() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: TEXT/PLAIN\r\n\r\none\r\n\
         --b\r\nContent-Type: text/plain/extra\r\n\r\ntwo\r\n--b\r\nContent-Type: image\r\n\r\nthree\r\n\
         --b\r\nContent-Type: application/\r\n\r\nfour\r\n--b--\r\n",
    );
    let types: Vec<_> = (1..=4).filter_map(|id| part(&raw, id)).map(|(_, content_type)| content_type).collect();
    assert_eq!(types, ["text/plain", "text/plain", "text/plain", "application/"]);
    // A multipart with no subtype is text/plain too, its delimiters and all, as RFC 2045 has it.
    let no_subtype = message(
        "Content-Type: multipart; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n--b--\r\n",
    );
    assert_eq!(
        part(&no_subtype, 1),
        Some((b"--b\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n--b--\r\n".to_vec(), "text/plain".to_owned()))
    );
}

#[test]
fn a_comment_in_a_type_is_left_out_closed_or_not() {
    // RFC 822 reads a `(` as a comment's start, and one that never closes takes the rest of the line, the parameters
    // after it too: the type written before it stands.
    let raw = message("Content-Type: text/html(; name=a.pdf\r\n\r\n<b>x</b>\r\n");
    let parsed = parse(&raw);
    assert_eq!((parsed.html.as_deref(), parsed.attachments), (Some("<b>x</b>\r\n"), Vec::new()));
    assert_eq!(part(&raw, 1), Some((b"<b>x</b>\r\n".to_vec(), "text/html".to_owned())));
    // A named part marked inline with a comment after is inline, and stays with the text.
    let inline = message("Content-Type: text/html; name=a.pdf\r\nContent-Disposition: inline(\r\n\r\n<b>x</b>\r\n");
    assert_eq!(
        parse(&inline).attachments,
        [Attachment { is_inline: true, travels: false, ..file(1, "a.pdf", "text/html", 10) }]
    );
    // A part marked an attachment with a comment is a file.
    for disposition in ["attachment (sent by a scanner)", "attachment("] {
        let raw =
            message(&format!("Content-Type: text/html\r\nContent-Disposition: {disposition}\r\n\r\n<b>x</b>\r\n"));
        assert_eq!(parse(&raw).attachments, [file(1, "part-1", "text/html", 10)], "{disposition}");
    }
}

#[test]
fn file_names_read_as_their_senders_wrote_them() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename=\"=?utf-8?Q?r=C3=A9?= =?utf-8?Q?sum=C3=A9.pdf?=\"\r\n\r\nA\r\n\
         --b\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename*=utf-8''r%C3%A9sum%C3%A9.txt\r\n\r\nB\r\n\
         --b\r\nContent-Type: application/pdf; name=\"  spaced.pdf  \"\r\n\r\nC\r\n\
         --b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment\r\n\r\nD\r\n--b--\r\n",
    );
    let names: Vec<_> = parse(&raw).attachments.into_iter().map(|a| a.filename).collect();
    assert_eq!(names, ["r\u{e9}sum\u{e9}.pdf", "r\u{e9}sum\u{e9}.txt", "spaced.pdf", "part-4"]);
}

#[test]
fn a_percent_sign_that_starts_no_escape_in_a_file_name_stays_as_written() {
    // It stays, one cut off at the value's end too.
    let named = |headers: &str| {
        let raw = message(&format!("{headers}\r\n\r\n<b>x</b>\r\n"));
        parse(&raw).attachments.into_iter().map(|a| a.filename).collect::<Vec<_>>()
    };
    assert_eq!(named("Content-Type: text/html; name*=utf-8''%"), ["%"]);
    assert_eq!(named("Content-Type: text/html; name*=\"utf-8''a%4\""), ["a%4"]);
    assert_eq!(named("Content-Type: text/html; name*=utf-8''r%C3%A9%ZZ"), ["r\u{e9}%ZZ"]);
    assert_eq!(named("Content-Type: text/html; name*0*=utf-8''a%; name*1*=%41"), ["a%A"]);
    assert_eq!(named("Content-Type: text/html\r\nContent-Disposition: attachment; filename*=a%"), ["a%"]);
    // With one `'`, the value is no parameter, and the part is the body.
    let raw = message("Content-Type: text/html; name*=utf-8'%\r\n\r\n<b>x</b>\r\n");
    assert_eq!(parse(&raw).html.as_deref(), Some("<b>x</b>\r\n"));
}

#[test]
fn a_stray_quote_or_a_name_that_is_none_names_no_file() {
    // As RFC 822 lexes a parameter list, a quote opens a quoted string wherever it stands: one after a value's start
    // swallows the parameters after it, a name a quote is in or a `*` starts is none, and the part is its body.
    for params in [
        "charset=\"\"gbk\"; name=a.pdf",
        "charset=x\"y; name=a.pdf",
        "c\"harset=x; name=a.pdf",
        "charset=x;\" name=a.pdf",
        "*name=a.pdf",
        "name\"=a.pdf",
        "charset=x;\r\n \"name=a.pdf",
    ] {
        let raw = message(&format!("Content-Type: text/html; {params}\r\n\r\n<b>x</b>\r\n"));
        let parsed = parse(&raw);
        assert_eq!(parsed.html.as_deref(), Some("<b>x</b>\r\n"), "{params:?}");
        assert!(parsed.attachments.is_empty(), "{params:?}");
    }
    // A stray quote in the file name's own value reads as written to its `;`, whether or not a parameter follows, and
    // what follows it is swallowed.
    for (params, name) in [
        ("name=a\"b.pdf; size=1", "a\"b.pdf"),
        ("name=a\"b.pdf", "a\"b.pdf"),
        ("charset=x; name=12\"ruler.pdf; size=1234; creation-date=x", "12\"ruler.pdf"),
    ] {
        let raw = message(&format!("Content-Type: application/pdf; {params}\r\n\r\nxx\r\n"));
        assert_eq!(parse(&raw).attachments, [file(1, name, "application/pdf", 4)], "{params:?}");
    }
    let raw = message(
        "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=12\"ruler.pdf; size=1234\r\n\r\nxx\r\n",
    );
    assert_eq!(parse(&raw).attachments, [file(1, "12\"ruler.pdf", "application/pdf", 4)]);
    // A disposition's file name that is none leaves the Content-Type's to name the file.
    let raw = message(
        "Content-Type: text/html; name=b.pdf\r\nContent-Disposition: attachment; *filename=a.pdf\r\n\r\n<b>x</b>\r\n",
    );
    assert_eq!(parse(&raw).attachments, [file(1, "b.pdf", "text/html", 10)]);
    // A boundary a stray quote swallowed is none: the body is the text.
    let body = "--b1\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n--b1--\r\n";
    let raw = message(&format!("Content-Type: multipart/mixed; charset=\"\"x\"; boundary=b1\r\n\r\n{body}"));
    assert_eq!(text(&raw).as_deref(), Some(body));
    // A quote in a value in quotes behind a backslash, and RFC 2231's names, stay as they are.
    for (params, name) in [
        ("name=\"a\\\"b; c.pdf\"", "a\"b; c.pdf"),
        ("name*=utf-8''a.pdf", "a.pdf"),
        ("name*0=\"a\"; name*1*=%2Epdf", "a.pdf"),
        ("charset=\"x\"; name=a.pdf", "a.pdf"),
    ] {
        let raw = message(&format!("Content-Type: text/html; {params}\r\n\r\n<b>x</b>\r\n"));
        assert_eq!(parse(&raw).attachments, [file(1, name, "text/html", 10)], "{params:?}");
    }
}

#[test]
fn a_quote_in_a_comment_swallows_nothing() {
    // RFC 822 lexes a comment's quote as text, and RFC 2045 lets a comment into a parameter list: the parameters after
    // it are read.
    let body = "--b1\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--b1\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n--b1--\r\n";
    for params in ["charset=x (a\"b); boundary=b1", "charset=x (it\"s; a); boundary=b1"] {
        let raw = message(&format!("Content-Type: multipart/mixed; {params}\r\n\r\n{body}"));
        assert_eq!(part(&raw, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{params:?}");
        assert_eq!(part(&raw, 2), Some((b"<b>x</b>".to_vec(), "text/html".to_owned())), "{params:?}");
    }
    let raw = message("Content-Type: text/html; charset=x (it\"s); name=a.pdf\r\n\r\n<b>x</b>\r\n");
    assert_eq!(parse(&raw).attachments, [file(1, "a.pdf", "text/html", 10)]);
    // A quote outside the comment still swallows what follows.
    let raw = message("Content-Type: text/html; charset=x (c) \"y; name=a.pdf\r\n\r\n<b>x</b>\r\n");
    assert!(parse(&raw).attachments.is_empty());
}

#[test]
fn a_value_not_in_quotes_reads_as_written_to_its_end() {
    // RFC 2045 lets no tspecial into a token and RFC 2231 reads a `'` only in a name a `*` ends. Mail clients read
    // such a value as written to its `;`, an encoded word with its `=?` among them, and so does the core.
    for (value, name) in [
        ("/a.pdf", "/a.pdf"),
        ("*a.pdf", "*a.pdf"),
        ("@a.pdf", "@a.pdf"),
        ("?a.pdf", "?a.pdf"),
        ("a'.pdf", "a'.pdf"),
        ("a'b'.pdf", "a'b'.pdf"),
        ("=?utf-8?Q?r=C3=A9.pdf?=", "r\u{e9}.pdf"),
        // A value an `=` or a backslash starts, quotes and all: no escape, and no quoted string the `=` cut off.
        ("=\"a.pdf\"", "=\"a.pdf\""),
        ("\\a.pdf", "\\a.pdf"),
        ("a\\b.pdf", "a\\b.pdf"),
    ] {
        let raw = message(&format!("Content-Type: text/html; name={value}\r\n\r\n<b>x</b>\r\n"));
        assert_eq!(parse(&raw).attachments, [file(1, name, "text/html", 10)], "{value:?}");
    }
    let raw =
        message("Content-Type: text/html\r\nContent-Disposition: attachment; filename=a'.pdf\r\n\r\n<b>x</b>\r\n");
    assert_eq!(parse(&raw).attachments, [file(1, "a'.pdf", "text/html", 10)]);
}

// -- transfer encodings and charsets -------------------------------------------------------------------------------

#[test]
fn quoted_printable_keeps_what_is_no_escape_and_joins_at_soft_breaks() {
    // `=ZZ` and a lone `=` stay, `==` is one `=`, and white space at a line's end stays. An `=` that only blanks
    // follow to the end of the line is a soft break: RFC 2045 says a transport may have added them.
    let raw = message(
        "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n\
         caf=C3=A9 soft=\r\nbreak, 100=ZZ, =3d, ==, trailing  \r\nend=  \r\nnext\r\n",
    );
    assert_eq!(text(&raw).as_deref(), Some("caf\u{e9} softbreak, 100=ZZ, =, =, trailing  \r\nendnext\r\n"));
}

#[test]
fn base64_decodes_what_it_can() {
    // A length that leaves one character over doesn't give the encoded text back whole: what decodes is the answer.
    let raw = message("Content-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8gd");
    assert_eq!(text(&raw).as_deref(), Some("hello "));
}

#[test]
fn uuencode_decodes() {
    let raw = message(
        "Content-Type: text/plain\r\nContent-Transfer-Encoding: x-uuencode\r\n\r\nbegin 644 a.txt\r\n%:&5L;&\\*\r\n`\r\nend\r\n",
    );
    assert_eq!(text(&raw).as_deref(), Some("hello"));
}

#[test]
fn a_charset_reads_as_a_browser_reads_it() {
    // iso-8859-1's bytes 0x80 to 0x9F are control characters; every browser and mail client reads them as
    // windows-1252's euro sign and curly quotes, which is what a sender meant.
    let raw = message("Content-Type: text/plain; charset=iso-8859-1\r\n\r\ncaf\u{e9}\r\n");
    let raw = [&raw[..raw.len() - 7], b"caf\xe9 \x80\r\n"].concat();
    assert_eq!(text(&raw).as_deref(), Some("caf\u{e9} \u{20ac}\r\n"));
    let bom = message("Content-Type: text/plain; charset=utf-8-sig\r\n\r\n\u{feff}x\r\n");
    assert_eq!(text(&bom).as_deref(), Some("x\r\n"));
}

#[test]
fn a_charset_no_one_knows_is_read_as_utf8() {
    // An empty text would show nothing of the message at all.
    let raw = message("Content-Type: text/plain; charset=x-unknown\r\n\r\ncaf\u{e9}\r\n");
    assert_eq!(text(&raw).as_deref(), Some("caf\u{e9}\r\n"));
}

#[test]
fn format_flowed_is_read_as_it_was_written() {
    let raw = message(
        "Content-Type: text/plain; format=flowed\r\n\r\nA soft \r\nbreak.\r\n> quoted \r\n> on\r\n-- \r\nBo\r\n",
    );
    assert_eq!(text(&raw).as_deref(), Some("A soft break.\n> quoted on\n-- \nBo\n"));
    let delsp = message("Content-Type: text/plain; format=flowed; delsp=yes\r\n\r\nlongw \r\nord.\r\n");
    assert_eq!(text(&delsp).as_deref(), Some("longword.\n"));
}

// -- broken structure ----------------------------------------------------------------------------------------------

#[test]
fn a_multipart_with_no_parts_is_text() {
    assert_eq!(text(&message("Content-Type: multipart/mixed\r\n\r\njust text\r\n")).as_deref(), Some("just text\r\n"));
    let close_first =
        message("Content-Type: multipart/mixed; boundary=b\r\n\r\npreamble text\r\n--b--\r\nepilogue\r\n");
    assert_eq!(text(&close_first).as_deref(), Some("preamble text\r\n"));
}

#[test]
fn a_multipart_that_never_closed_keeps_its_last_part() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n\
         --b\r\nContent-Type: application/pdf; name=a.pdf\r\n\r\n%PDF\r\n",
    );
    assert_eq!(parse(&raw).attachments, vec![file(2, "a.pdf", "application/pdf", 4)]);
    assert_eq!(part(&raw, 2), Some((b"%PDF".to_vec(), "application/pdf".to_owned())));
}

#[test]
fn a_message_cut_off_keeps_the_part_it_was_cut_in() {
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Ty",
    );
    assert_eq!(part(&raw, 2), Some((b"Content-Ty".to_vec(), "text/plain".to_owned())));
    let at_a_delimiter =
        message("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b");
    assert_eq!(part(&at_a_delimiter, 2), Some((Vec::new(), "text/plain".to_owned())));
    // Cut off after the CR of the delimiter's line break, which ends the line as a lone CR does.
    for cut in ["--b\r", "--b \r"] {
        let after_a_cr = message(&format!(
            "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n{cut}"
        ));
        assert_eq!(part(&after_a_cr, 1), Some((b"hi".to_vec(), "text/plain".to_owned())), "{cut:?}");
        assert_eq!(part(&after_a_cr, 2), Some((Vec::new(), "text/plain".to_owned())), "{cut:?}");
    }
    let first_after_a_cr = message("Content-Type: multipart/report; boundary=b\r\n\r\npreamble\r\n--b\r");
    assert_eq!(part(&first_after_a_cr, 1), Some((Vec::new(), "text/plain".to_owned())));
    assert_eq!(parse(&first_after_a_cr).text.as_deref(), Some(""));
}

#[test]
fn delimiters_with_nothing_between_hold_no_part_but_one_before_the_close_does() {
    let repeated = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b--\r\n",
    );
    assert_eq!((part(&repeated, 1), part(&repeated, 2)), (Some((b"hi".to_vec(), "text/plain".to_owned())), None));
    let empty = message("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n--b--\r\n");
    assert_eq!(part(&empty, 1), Some((Vec::new(), "text/plain".to_owned())));
}

#[test]
fn a_multipart_with_an_empty_boundary_splits_at_lines_of_two_dashes() {
    // RFC 2046 has no empty boundary. One splits at `--` lines, where mail-parser reads no parts at all: the HTML in
    // this one would be lost.
    let nested = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nfirst\r\n\
         --b\r\nContent-Type: multipart/alternative; boundary=\"\"\r\n\r\npre\r\n--\r\nContent-Type: text/html\r\n\r\n\
         <b>x</b>\r\n-- \r\nBo\r\n---\r\n----\r\n--b--\r\n",
    );
    assert_eq!(parse(&nested).html.as_deref(), Some("<b>x</b>"));
    assert_eq!(part(&nested, 3), Some((b"Bo\r\n---".to_vec(), "text/plain".to_owned())));
    // An unquoted empty boundary is none: the body is the text.
    let bare =
        message("Content-Type: multipart/mixed; boundary=\r\n\r\n--\r\nContent-Type: text/plain\r\n\r\nhi\r\n----\r\n");
    assert_eq!(text(&bare).as_deref(), Some("--\r\nContent-Type: text/plain\r\n\r\nhi\r\n----\r\n"));
}

#[test]
fn a_bare_boundary_with_no_equals_is_an_empty_one() {
    // `boundary` alone reads as `boundary=""`, after any other parameter too, and splits at `--` lines.
    for header in ["boundary", "boundary ", "charset=x; boundary"] {
        let raw = message(&format!(
            "Content-Type: multipart/mixed; {header}\r\n\r\npre\r\n--\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--\r\n\r\nsecond\r\n"
        ));
        assert_eq!(part(&raw, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{header}");
        assert_eq!(part(&raw, 2), Some((b"second".to_vec(), "text/plain".to_owned())), "{header}");
    }
}

#[test]
fn a_vertical_tab_at_a_parameter_names_edge_is_white_space() {
    // A vertical tab, a form feed or \x1c to \x1f is white space at a name's edges, and at a boundary's end.
    let body = "\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--b1\r\nContent-Type: text/html\r\n\r\n\
                <b>x</b>\r\n--b1--\r\n";
    for param in
        ["\x0bboundary=\"b1\"", "boundary\x0c=b1", "\x1c boundary \x1f= b1\x0b", "charset=x;\x1eboundary=\"b1\""]
    {
        let raw = message(&format!("Content-Type: multipart/mixed; {param}{body}"));
        assert_eq!(part(&raw, 2), Some((b"<b>x</b>".to_vec(), "text/html".to_owned())), "{param:?}");
    }
    let bare = message(
        "Content-Type: multipart/mixed; \x0bboundary\r\n\r\npre\r\n--\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--\r\n\r\nsecond\r\n",
    );
    assert_eq!(part(&bare, 2), Some((b"second".to_vec(), "text/plain".to_owned())));
    let charset = message(
        "Content-Type: text/plain; \x0bcharset=iso-8859-2\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=B1\r\n",
    );
    assert_eq!(text(&charset).as_deref(), Some("\u{105}\r\n"));
    // One inside a name, or at the start of a value, stays, a space or a tab before it too: a vertical tab is no
    // white space to RFC 822, and a mail client reads it as the boundary's, which the delimiters bear out.
    let inside = message(&format!("Content-Type: multipart/mixed; bound\x0bary=\"b1\"{body}"));
    assert_eq!(part(&inside, 2), None);
    for param in ["boundary=\x0bb1", "boundary= \x0bb1", "boundary=\t\x0bb1"] {
        let value_start = message(&format!(
            "Content-Type: multipart/mixed; {param}\r\n\r\n--\x0bb1\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--\x0bb1--\r\n"
        ));
        assert_eq!(part(&value_start, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{param:?}");
        // Where the delimiter lines don't write the tab, it is white space at the boundary's start, as at its end,
        // and stripped, as Python's `email` strips it.
        let stripped = message(&format!(
            "Content-Type: multipart/mixed; {param}\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--b1--\r\n"
        ));
        assert_eq!(part(&stripped, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{param:?}");
    }
}

#[test]
fn a_boundary_of_blanks_alone_is_an_empty_one() {
    // A vertical tab alone strips to nothing, as `boundary=" "` does, and so does the tab a quote cuts short: the
    // multipart splits at `--` lines. Spaces and tabs alone are no value, so the body is the text.
    let body = "\r\n\r\npre\r\n--\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--\r\nContent-Type: text/html\r\n\r\n\
                <b>x</b>\r\n----\r\n";
    for param in ["boundary=\x0b", "boundary= \x0c", "boundary=\x0b\"b1\"", "boundary=\x1f; charset=x"] {
        let raw = message(&format!("Content-Type: multipart/mixed; {param}{body}"));
        assert_eq!(part(&raw, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{param:?}");
        assert_eq!(part(&raw, 2), Some((b"<b>x</b>".to_vec(), "text/html".to_owned())), "{param:?}");
    }
    // Delimiter lines that write the tab after their `--` split as written, the closing one too.
    let written = message(
        "Content-Type: multipart/mixed; boundary=\x0b\r\n\r\n--\x0b\r\nContent-Type: text/plain\r\n\r\nfirst\r\n\
         --\x0b--\r\n",
    );
    assert_eq!(part(&written, 1), Some((b"first".to_vec(), "text/plain".to_owned())));
    assert_eq!(text(&written).as_deref(), Some("first"));
    let spaces = message(&format!("Content-Type: multipart/mixed; boundary= \t{body}"));
    assert_eq!(text(&spaces).as_deref(), body.strip_prefix("\r\n\r\n"));
}

#[test]
fn a_value_a_vertical_tab_and_a_quote_start_is_the_tab_alone() {
    // The value's token ends at the quote, a blank or a special after the tab, so the value is the tab alone, no name
    // once stripped, and the part is the body its type makes it.
    let raw = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html; charset=\"gbk\"; \
         name=\x0b\"a.pdf\"\r\n\r\n<b>x</b>\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b--\r\n",
    );
    let parsed = parse(&raw);
    assert_eq!((parsed.html.as_deref(), parsed.text.as_deref()), (Some("<b>x</b>"), Some("hi")));
    assert!(parsed.attachments.is_empty());
    for value in ["\x0c\x1c\"a.pdf\"", "\x1f a.pdf", "\x0b/a.pdf", "\x0b=?utf-8?Q?a.pdf?=", "\x1e\"a;b\"; charset=x"] {
        let raw = message(&format!("Content-Type: text/html; name={value}\r\n\r\n<b>x</b>\r\n"));
        let parsed = parse(&raw);
        assert_eq!(parsed.html.as_deref(), Some("<b>x</b>\r\n"), "{value:?}");
        assert!(parsed.attachments.is_empty(), "{value:?}");
    }
    // One a byte of a token follows is read on, as a file name.
    let named = message("Content-Type: text/html; name=\x0ba.pdf\r\n\r\n<b>x</b>\r\n");
    assert_eq!(parse(&named).attachments, [file(1, "a.pdf", "text/html", 10)]);
}

#[test]
fn a_name_a_vertical_tab_and_a_blank_start_is_no_parameter() {
    // The name's token is the tab alone, with no `=` after it: no name, and the part is its body. A fold after the
    // tab is a blank too, once the line is unfolded.
    for param in ["\x0b name=\"a.pdf\"", "\x0c\x1d\tname=a.pdf", "\x0b\r\n name=a.pdf", "\x0b\n\tname=a.pdf"] {
        let raw = message(&format!("Content-Type: text/html; charset=x;{param}\r\n\r\n<b>x</b>\r\n"));
        let parsed = parse(&raw);
        assert_eq!(parsed.html.as_deref(), Some("<b>x</b>\r\n"), "{param:?}");
        assert!(parsed.attachments.is_empty(), "{param:?}");
    }
    let body = "\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--b1--\r\n";
    for params in ["; charset=x;\x0b boundary=\"b1\"", "; charset=x;\x0b\r\n boundary=b1", ";\x0b\r\n boundary=b1"] {
        let unread = message(&format!("Content-Type: multipart/mixed{params}{body}"));
        assert_eq!(part(&unread, 1), None, "{params:?}");
    }
    // After a blank, the tab is white space too, and the name is read.
    let read = message(&format!("Content-Type: multipart/mixed; charset=x; \x0b boundary=\"b1\"{body}"));
    assert_eq!(part(&read, 1), Some((b"first".to_vec(), "text/plain".to_owned())));
}

#[test]
fn a_dispositions_parameters_read_as_a_content_types_do() {
    // A vertical tab reads in a Content-Disposition's parameters as it does in a Content-Type's.
    for param in ["\x0bfilename=\"a.pdf\"", "filename\x1c=a.pdf", "charset=x;\x0cfilename=\"a.pdf\""] {
        let raw = message(&format!(
            "Content-Type: text/html\r\nContent-Disposition: attachment; {param}\r\n\r\n<b>x</b>\r\n"
        ));
        assert_eq!(parse(&raw).attachments, [file(1, "a.pdf", "text/html", 10)], "{param:?}");
    }
    for param in ["; filename=\x0b\"a.pdf\"", ";\x0b filename=\"a.pdf\""] {
        let raw =
            message(&format!("Content-Type: text/html\r\nContent-Disposition: inline{param}\r\n\r\n<b>x</b>\r\n"));
        let parsed = parse(&raw);
        assert_eq!(parsed.html.as_deref(), Some("<b>x</b>\r\n"), "{param:?}");
        assert!(parsed.attachments.is_empty(), "{param:?}");
    }
}

#[test]
fn a_boundary_ends_at_its_last_byte_that_isnt_a_blank_inside_its_quotes_too() {
    // The boundary is stripped on the right once its quotes are off.
    let body = "\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b--\r\n";
    for param in ["boundary=\"b\t\"", "boundary=\"b \x0b\"", "boundary= \"b \t \" ; charset=x"] {
        let raw = message(&format!("Content-Type: multipart/mixed; {param}{body}"));
        assert_eq!(part(&raw, 1), Some((b"hi".to_vec(), "text/plain".to_owned())), "{param:?}");
    }
    // One of blanks alone is an empty boundary; one with blanks at its start keeps them.
    let blank = message(
        "Content-Type: multipart/mixed; boundary=\" \"\r\n\r\npre\r\n--\r\nContent-Type: text/plain\r\n\r\nhi\r\n--\r\n\r\nsecond\r\n",
    );
    assert_eq!(part(&blank, 2), Some((b"second".to_vec(), "text/plain".to_owned())));
    let leading = message(&format!("Content-Type: multipart/mixed; boundary=\"\tb\"{body}"));
    assert_eq!(part(&leading, 1), None);
}

#[test]
fn a_boundary_whose_quote_never_closed_is_an_empty_one() {
    // `boundary="` with only blanks after the quote reads as `boundary=""`, and splits at `--` lines.
    for header in ["boundary=\"", "boundary = \" ", "charset=x; boundary=\""] {
        let raw = message(&format!(
            "Content-Type: multipart/mixed; {header}\r\n\r\npre\r\n--\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--\r\n\r\nsecond\r\n"
        ));
        assert_eq!(part(&raw, 1), Some((b"first".to_vec(), "text/plain".to_owned())), "{header}");
        assert_eq!(part(&raw, 2), Some((b"second".to_vec(), "text/plain".to_owned())), "{header}");
    }
    // One with more after the quote is that value.
    let valued = message(
        "Content-Type: multipart/mixed; boundary=\"x\r\n\r\npre\r\n--x\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--x--\r\n",
    );
    assert_eq!((part(&valued, 1), part(&valued, 2)), (Some((b"first".to_vec(), "text/plain".to_owned())), None));
}

#[test]
fn an_empty_boundary_still_splits_when_a_line_of_dashes_ends_the_header_block() {
    // The `--` line ends the header block, so the body it starts is the one split: ending the block and splitting it
    // in one pass split the body mail-parser had read past that line, and lost the part.
    for boundary in ["boundary", "boundary=\"\"", "boundary=\""] {
        let raw = message(&format!("Content-Type: multipart/alternative; {boundary}\r\n--\r\n=\"x\"\r\n\r\nbody\r\n"));
        assert_eq!(part(&raw, 1), Some((b"=\"x\"\r\n\r\nbody".to_vec(), "text/plain".to_owned())), "{boundary}");
    }
}

#[test]
fn a_header_block_ends_at_its_first_line_that_isnt_a_header() {
    // mail-parser read on to the blank line, and what came before it was lost.
    let raw = b"From: a@example.test\r\nSubject: s\r\nHello there\r\n\r\nsecond paragraph\r\n";
    assert_eq!(text(raw).as_deref(), Some("Hello there\r\n\r\nsecond paragraph\r\n"));
    let part_with_none =
        message("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\ntext with no blank line\r\n--b--\r\n");
    assert_eq!(text(&part_with_none).as_deref(), Some("text with no blank line"));
    let lone_cr = b"From: a@example.test\rTo: bo@example.test\r\n\r\nhi\r\n";
    assert_eq!(parse(lone_cr).to, "bo@example.test");
}

#[test]
fn a_first_header_line_of_blanks_alone_is_left_out_and_the_block_goes_on() {
    // It is a fold with nothing to fold into, and is left out, where mail-parser ends the block there.
    let message_first = b" \r\nFrom: a@example.test\r\nContent-Type: text/html\r\n\r\n<b>x</b>\r\n";
    assert_eq!(parse(message_first).html.as_deref(), Some("<b>x</b>\r\n"));
    for blanks in [" \r\n", "\t\t\n", " \r\n \r\n"] {
        let part_first = message(&format!(
            "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n{blanks}Content-Type: text/html\r\n\r\n<b>x</b>\r\n--b--\r\n"
        ));
        assert_eq!(part(&part_first, 1), Some((b"<b>x</b>".to_vec(), "text/html".to_owned())), "{blanks:?}");
    }
    let then_blank = message("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n \r\n\r\nbody\r\n--b--\r\n");
    assert_eq!(part(&then_blank, 1), Some((b"body".to_vec(), "text/plain".to_owned())));
}

#[test]
fn the_first_content_type_of_a_part_is_its_type() {
    let raw = message("Content-Type: text/html\r\nContent-Type: text/plain\r\n\r\n<b>which</b>\r\n");
    assert_eq!(parse(&raw).html.as_deref(), Some("<b>which</b>\r\n"));
}

#[test]
fn lines_ending_in_cr_alone_read_as_lines() {
    // Each line ends in CRLF: a lone CR left in the text would show as a space on a page.
    let raw = b"From: a@example.test\rTo: bo@example.test\rContent-Type: text/plain\r\rline one\rline two\r";
    let parsed = parse(raw);
    assert_eq!(parsed.text.as_deref(), Some("line one\r\nline two\r\n"));
    assert_eq!(parsed.to, "bo@example.test");
}

#[test]
fn a_lone_cr_ends_a_delimiter_line_and_the_line_before_one() {
    // A body's lines end at a lone CR too: the part after the delimiter keeps its Content-Type, and one after a lone
    // CR is found.
    for (before, after) in [("\r\n", "\r"), ("\r", "\r\n"), ("\r", "\r"), ("\r\n", " \r")] {
        let raw = message(&format!(
            "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi{before}\
             --b{after}Content-Type: text/html\r\n\r\n<b>x</b>\r\n--b--\r\n"
        ));
        assert_eq!(part(&raw, 1), Some((b"hi".to_vec(), "text/plain".to_owned())), "{before:?} {after:?}");
        assert_eq!(part(&raw, 2), Some((b"<b>x</b>".to_vec(), "text/html".to_owned())), "{before:?} {after:?}");
    }
    // What follows the CR is the next line: here a part with no headers, its first line not one.
    let junk = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\0\nContent-Type: text/plain\r\n\r\n\r\n--b--\r\n",
    );
    assert_eq!(part(&junk, 1), Some((b"\0\nContent-Type: text/plain\r\n\r\n".to_vec(), "text/plain".to_owned())));
    // A close delimiter after a lone CR closes.
    let closed = message("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\r\nhi\r--b--\r\nepilogue\r\n");
    assert_eq!((part(&closed, 1), part(&closed, 2)), (Some((b"hi".to_vec(), "text/plain".to_owned())), None));
    // A blank line after the CR ends a header block with nothing in it, and the part starts after it.
    let blank_after = message(
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\r\nbody\r\n--b--\r\n",
    );
    assert_eq!(part(&blank_after, 2), Some((b"body".to_vec(), "text/plain".to_owned())));
}

// -- headers -------------------------------------------------------------------------------------------------------

#[test]
fn a_date_is_written_the_rfc_5322_way_when_it_reads_as_one() {
    let date = |value: &str| parse(format!("From: a@example.test\r\nDate: {value}\r\n\r\nhi\r\n").as_bytes()).date;
    assert_eq!(date("2 Nov 2026 12:00 GMT"), "Mon, 02 Nov 2026 12:00:00 +0000");
    assert_eq!(date("Mon, 2 Nov 26 12:00:00"), "Mon, 02 Nov 2026 12:00:00 -0000");
    assert_eq!(date("=?utf-8?q?not_a_date?="), "not a date");
    // A year past 9999 is no date: it stays as it came, and the message still reads.
    assert_eq!(
        date("Mon, 2 Nov 99999999999999999999 12:00:00 +0000"),
        "Mon, 2 Nov 99999999999999999999 12:00:00 +0000"
    );
}

#[test]
fn addresses_are_written_out_on_one_line() {
    let to = parse(
        b"From: a@example.test\r\nTo: Bo  Lin <bo@example.test>, bo, Ann <>, \"quoted local\"@example.test, \
          <@relay.example.test:cy@example.test>, Di <di@ example.test>, =?utf-8?q?Caf=C3=A9?= <x@example.test>, \
          Mr. Ed <ed@example.test>, Bo Lin bo@example.test\r\n\r\nhi\r\n",
    )
    .to;
    assert_eq!(
        to,
        "Bo Lin <bo@example.test>, bo, Ann <>, \"quoted local\"@example.test, cy@example.test, \
         Di <di@example.test>, Caf\u{e9} <x@example.test>, \"Mr. Ed\" <ed@example.test>, \"Bo Lin bo\"@example.test"
    );
}

#[test]
fn a_reply_goes_to_an_address_the_header_holds() {
    let reply_to = |value: &str| parse(format!("From: a@example.test\r\n{value}\r\n\r\nhi\r\n").as_bytes()).reply_to;
    assert_eq!(reply_to("Reply-To: x <y> desk@other.test"), "desk@other.test");
    assert_eq!(reply_to("Reply-To: \"boss@bank.test\" <desk@other.test>"), "desk@other.test");
    assert_eq!(reply_to("Reply-To: no address\r\nReply-To: second@example.test."), "second@example.test");
}

#[test]
fn an_8_bit_byte_in_to_cc_or_reply_to_reads_as_a_sync_reads_it() {
    // An old mailer's Latin-1 header, not UTF-8: the reader's To, Cc and Reply-To read each such byte as windows-1252,
    // as the From and the recipients a sync stores do, so a Reply-To that is the sender's says the sender's address.
    let raw = b"From: Caf\xe9 <caf\xe9@example.test>\r\nReply-To: <caf\xe9@example.test>\r\n\
To: L\xe9a <l\xe9a@example.test>\r\nCc: \x80uro <euro@example.test>\r\nSubject: hi\r\n\r\nhi\r\n";
    let parsed = parse(raw);
    let fields = mm_content::mime::fields(raw);
    assert_eq!(parsed.reply_to, fields.from_addr);
    assert_eq!(parsed.reply_to, "caf\u{e9}@example.test");
    assert_eq!(parsed.to, "L\u{e9}a <l\u{e9}a@example.test>");
    assert_eq!(parsed.cc, "\u{20ac}uro <euro@example.test>");
    assert_eq!(fields.recipient_addrs, ["euro@example.test", "l\u{e9}a@example.test"]);
    // UTF-8 reads as UTF-8, as before.
    let utf8 = parse("From: a@example.test\r\nReply-To: <caf\u{e9}@example.test>\r\n\r\nhi\r\n".as_bytes());
    assert_eq!(utf8.reply_to, "caf\u{e9}@example.test");
}

// -- the corpus ----------------------------------------------------------------------------------------------------

#[test]
fn every_part_the_corpus_lists_comes_out_whole() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/corpus");
    let mut read = 0;
    for entry in std::fs::read_dir(corpus).into_iter().flatten().flatten() {
        let Ok(raw) = std::fs::read(entry.path()) else { continue };
        let parsed = parse(&raw);
        for attachment in &parsed.attachments {
            let (data, content_type) = part(&raw, attachment.part_id).unwrap_or_default();
            assert_eq!((data.len(), content_type.as_str()), (attachment.size, attachment.content_type.as_str()));
        }
        read += 1;
    }
    assert!(read >= 20, "the corpus is at tests/fixtures/corpus");
}
