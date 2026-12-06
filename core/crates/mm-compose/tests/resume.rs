//! A saved draft read back into the composer: the drafts in `fixtures/resume_oracle.json` (the corpus's, the core's
//! hand-made MIME cases, a battery of Subject, To, Bcc and threading headers, drafts the builder writes and hard ones),
//! each with the answer recorded for it.
//!
//! Left out of the oracle, where this reader parts from it on purpose or at the edges: an attached email, which comes
//! back as it was sent; base64 cut short or padded mid-line; and a part's header nested past what `headers` reads, or a
//! multipart whose boundary is empty.
#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use mm_compose::attachments;
use mm_compose::builder::{build_message, thread_ids};
use mm_compose::resume;
use mm_compose::spec::{Attachment, Draws, MessageSpec, Minting};
use mm_kernel::seams::Moment;
use serde_json::{Value, json};

/// The oracle's text for bytes: each character one byte.
fn latin1(s: &str) -> Vec<u8> {
    s.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect()
}

/// What this crate reads of a draft, in the oracle's shape.
fn answer(raw: &[u8]) -> Value {
    let draft = match resume::read(raw) {
        Ok(draft) => draft,
        Err(refused) => return json!({"result": {"refused": refused.said}}),
    };
    let result = match resume::resume_files(raw) {
        Ok((files, inline)) => json!({
            "files": files.iter().map(|f| {
                let mut file = json!({"filename": f.filename, "content_type": f.content_type, "size": f.size, "b64": f.b64});
                if let Some(cid) = &f.cid {
                    file["cid"] = json!(cid);
                }
                file
            }).collect::<Vec<_>>(),
            "inline": inline,
        }),
        Err(refused) => json!({"refused": refused.said}),
    };
    let (irt, refs) = thread_ids(draft.in_reply_to.as_deref(), draft.references.as_deref());
    json!({
        "subject": draft.subject, "to": draft.to, "cc": draft.cc, "bcc": draft.bcc, "irt": irt, "refs": refs,
        "text": draft.text, "html": draft.html, "result": result,
    })
}

#[test]
fn each_draft_reopens_as_the_oracle_recorded_it() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/resume_oracle.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(cases.len() > 400, "the oracle holds its cases");
    let mut differ = Vec::new();
    for case in &cases {
        let mine = answer(&latin1(case["raw"].as_str().unwrap()));
        for (field, theirs) in case["expected"].as_object().unwrap() {
            if mine.get(field) != Some(theirs) {
                let shown = |v: Option<&Value>| {
                    v.map(Value::to_string).unwrap_or_default().chars().take(300).collect::<String>()
                };
                differ.push(format!(
                    "{}: {field} is {}, recorded {}",
                    case["name"].as_str().unwrap(),
                    shown(mine.get(field)),
                    shown(Some(theirs))
                ));
            }
        }
    }
    assert!(differ.is_empty(), "{} differences:\n{}", differ.len(), differ.join("\n"));
}

#[test]
fn an_attached_email_comes_back_as_it_was_sent() {
    let inner = "From: Bo <bo@example.test>\r\nSubject: Inner\r\n\r\nThe forwarded text.\r\n";
    let raw = format!(
        "From: ada@example.test\r\nSubject: Fwd\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\
         Content-Type: text/plain\r\n\r\nHave a look.\r\n--b\r\nContent-Type: message/rfc822\r\n\
         Content-Disposition: attachment; filename=Inner.eml\r\n\r\n{inner}--b--\r\n"
    );
    let (files, inline) = resume::resume_files(raw.as_bytes()).unwrap();
    assert_eq!(inline, 0);
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].filename.as_str(), files[0].content_type.as_str()), ("Inner.eml", "message/rfc822"));
    // Its bytes as written, but for the line end before the delimiter, which is the delimiter's (RFC 2046).
    assert_eq!(files[0].size, inner.len() - 2);
}

#[derive(Debug)]
struct Counting(Mutex<u64>);

impl Draws for Counting {
    fn number(&self) -> u64 {
        let mut n = self.0.lock().unwrap();
        *n += 0x0101_0101_0101_0101;
        *n
    }
}

/// A draft holding these files, built as a save builds it.
fn draft_with(files: Vec<Attachment>) -> Vec<u8> {
    let spec = MessageSpec {
        account: "ada@example.test".to_owned(),
        account_name: "Ada Lin".to_owned(),
        to: vec!["bo@example.test".to_owned()],
        subject: "Fwd: Swatches".to_owned(),
        text: "Have a look.".to_owned(),
        attachments: files,
        ..MessageSpec::default()
    };
    let draws = Counting(Mutex::new(0));
    build_message(&spec, true, Minting { now: Moment::from_micros(0), pid: 1, draws: &draws }).unwrap().raw
}

#[test]
fn a_forward_of_broken_parameters_reopens_with_the_files_it_took() {
    // Each part's parameters break one of the rarer ways (#48): a forward takes along what the core offers as a file,
    // and a draft saved with those files opens again with each, named and typed as it was.
    let cases: [(&str, &[&str]); 12] = [
        ("Content-Type: text/html; charset=\"\"gbk\"; name=a.pdf", &[]),
        ("Content-Type: text/html; c\"harset=x; name=a.pdf", &[]),
        ("Content-Type: text/html; charset=x;\" name=a.pdf", &[]),
        ("Content-Type: text/html; *name=a.pdf", &[]),
        ("Content-Type: text/html; name\"=a.pdf", &[]),
        ("Content-Type: text/html; name=/a.pdf", &["/a.pdf"]),
        ("Content-Type: text/html; name=a'.pdf", &["a'.pdf"]),
        ("Content-Type: text/html; name==?utf-8?Q?r=C3=A9.pdf?=", &["r\u{e9}.pdf"]),
        ("Content-Type: text/html(; name=a.pdf", &[]),
        ("Content-Type: text/html; name=a.pdf\r\nContent-Disposition: inline(", &[]),
        ("Content-Type: text/html\r\nContent-Disposition: attachment (scanned)", &["attachment"]),
        ("Content-Type: text/html\r\nContent-Disposition: attachment; filename=\"a\\\"b; c.pdf\"", &["a\"b; c.pdf"]),
    ];
    for (headers, names) in cases {
        let raw = format!(
            "From: Bo <bo@example.test>\r\nTo: ada@example.test\r\nSubject: Swatches\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nSee.\r\n\
             --b\r\n{headers}\r\n\r\n<b>x</b>\r\n--b--\r\n"
        );
        let taken = attachments::extract(Some(raw.as_bytes()));
        let taken_names: Vec<&str> = taken.iter().map(|file| file.filename.as_str()).collect();
        assert_eq!(taken_names, names, "{headers:?}");
        let kinds: Vec<_> = taken.iter().map(|file| (file.filename.clone(), file.content_type.clone())).collect();
        let (files, inline) = resume::resume_files(&draft_with(taken)).unwrap();
        assert_eq!(inline, 0, "{headers:?}");
        let reopened: Vec<_> = files.into_iter().map(|file| (file.filename, file.content_type)).collect();
        assert_eq!(reopened, kinds, "{headers:?}");
    }
}

#[test]
fn a_draft_reopens_with_files_named_the_ways_a_parameter_breaks() {
    // A save writes each name in quotes, so a quote, a backslash, a `;`, a tspecial, a `*` or a `'` comes back as it
    // was.
    let names = [
        "a\"b; c.pdf",
        "\\a.pdf",
        "(a).pdf",
        "a'.pdf",
        "a'b'.pdf",
        "/a.pdf",
        "*a.pdf",
        "=?a.pdf",
        "name=a.pdf",
        "\"a.pdf",
    ];
    let files = names
        .iter()
        .map(|name| Attachment {
            filename: (*name).to_owned(),
            content_type: "application/pdf".to_owned(),
            data: b"%PDF".to_vec(),
            ..Attachment::default()
        })
        .collect();
    let (reopened, _) = resume::resume_files(&draft_with(files)).unwrap();
    let reopened: Vec<&str> = reopened.iter().map(|file| file.filename.as_str()).collect();
    assert_eq!(reopened, names);
}
