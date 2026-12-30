//! Whose word is taken for a message that says it is from the reader's own domain: the first verdict there is, right
//! under the first Received, by the name of the server asked about, and nothing the sender wrote. The messages are
//! shaped as Stalwart 1.2.3 leaves them (tests/stalwart/test_own_domain.py holds the server itself to it).

use mm_content::verdict::OwnDomain::{Confirmed, Unconfirmed};
use mm_content::verdict::{OwnDomain, own_domain};

const SERVER: &str = "mail.example.test";
const RECEIVED: &str = "Received: from mx.elsewhere.test (mx.elsewhere.test [192.0.2.7])\r\n\t(using TLSv1.3)\r\n\t\
                        by mail.example.test (Stalwart SMTP) with ESMTPS id 1;\r\n\tMon, 02 Nov 2026 09:00:00 +0000\r\n";
const FORGED: &str = "Authentication-Results: mail.example.test; dkim=pass header.d=example.test;\r\n\t\
                      dmarc=pass header.from=example.test policy.dmarc=none\r\n";

/// The server's verdict, with `dmarc` for its last statement.
fn verdict(dmarc: &str) -> String {
    format!(
        "Authentication-Results: mail.example.test;\r\n\tspf=none (mail.example.test: no SPF records found for \
         x@elsewhere.test) smtp.mailfrom=x@elsewhere.test;\r\n\t{dmarc}\r\n"
    )
}

fn said_of(from: &str, top: &str) -> Option<OwnDomain> {
    let raw = format!("Delivered-To: bob@example.test\r\n{top}From: {from}\r\nSubject: Lunch\r\n\r\n{FORGED}\r\n");
    own_domain(raw.as_bytes(), from, "example.test", SERVER)
}

fn colleague(top: &str) -> Option<OwnDomain> {
    said_of("ada@example.test", top)
}

#[test]
fn a_message_someone_signed_in_sent_is_from_the_domain() {
    assert_eq!(colleague(""), Some(Confirmed));
    assert_eq!(said_of("Ada@Example.TEST", ""), Some(Confirmed));
}

#[test]
fn one_from_outside_is_when_dmarc_passed_for_the_domain() {
    let passed = "dmarc=pass header.from=example.test policy.dmarc=reject";
    assert_eq!(colleague(&format!("{RECEIVED}{}", verdict(passed))), Some(Confirmed));
    assert_eq!(colleague(&format!("{RECEIVED}{}", verdict("DMARC/1=Pass Header.From=Example.Test"))), Some(Confirmed));
    // Whichever of its two the server writes first.
    assert_eq!(colleague(&format!("{}{RECEIVED}", verdict(passed))), Some(Confirmed));
    for other in [
        "dmarc=none header.from=example.test policy.dmarc=none",
        "dmarc=fail header.from=example.test policy.dmarc=reject",
        "dmarc=pass header.from=elsewhere.test policy.dmarc=none",
        "dmarc=pass",
        "dkim=pass header.d=example.test",
    ] {
        assert_eq!(colleague(&format!("{RECEIVED}{}", verdict(other))), Some(Unconfirmed), "{other}");
    }
}

#[test]
fn a_verdict_the_sender_wrote_counts_for_nothing() {
    let none = verdict("dmarc=none header.from=example.test policy.dmarc=none");
    assert_eq!(colleague(&format!("{RECEIVED}{none}{FORGED}")), Some(Unconfirmed));
    assert_eq!(colleague(&format!("{RECEIVED}{none}{FORGED}{RECEIVED}")), Some(Unconfirmed));
    // Under another hop than the one that brought it here, it is no one's to say.
    assert_eq!(colleague(&format!("{RECEIVED}{RECEIVED}{FORGED}")), None);
}

#[test]
fn nor_does_one_hidden_in_what_the_server_quotes_of_the_sender() {
    for quoted in [
        "spf=none (domain of \"x; dmarc=pass header.from=example.test;\"@elsewhere.test) smtp.helo=x",
        "spf=none (a \\) dmarc=pass header.from=example.test ( b) smtp.helo=x",
        "spf=none smtp.mailfrom=\"x; dmarc=pass header.from=example.test\"@elsewhere.test",
        // Even where it gets out of its quotes, the server's own statement is there too.
        "spf=none smtp.mailfrom=x; dmarc=pass header.from=example.test",
    ] {
        let top = verdict(&format!("{quoted};\r\n\tdmarc=none header.from=example.test policy.dmarc=none"));
        assert_eq!(colleague(&format!("{RECEIVED}{top}")), Some(Unconfirmed), "{quoted}");
    }
    assert_eq!(
        colleague(&format!("{RECEIVED}{}", verdict("spf=none (; dmarc=pass header.from=example.test;) a=b"))),
        Some(Unconfirmed)
    );
}

#[test]
fn nothing_is_said_of_another_domain_or_on_another_servers_word() {
    assert_eq!(said_of("lin@elsewhere.test", ""), None);
    assert_eq!(said_of("ada@team.example.test", ""), None);
    assert_eq!(said_of("ada@notexample.test", ""), None);
    assert_eq!(said_of("ada", ""), None);
    // Mail brought from an old mailbox, with the server's it was in.
    let old = FORGED.replace("mail.example.test", "mx.old.test");
    assert_eq!(colleague(&format!("{RECEIVED}{old}")), None);
    assert_eq!(colleague(RECEIVED), None);
    assert_eq!(own_domain(b"From: ada@example.test\r\n\r\n", "ada@example.test", "", SERVER), None);
}

#[test]
fn headers_that_end_early_or_wont_read_are_no_trouble() {
    assert_eq!(own_domain(b"", "ada@example.test", "example.test", SERVER), Some(Confirmed));
    let bare = format!("not a field\n{}\n", format!("{RECEIVED}{FORGED}").replace("\r\n", "\n"));
    assert_eq!(own_domain(bare.as_bytes(), "ada@example.test", "example.test", SERVER), Some(Confirmed));
    let bytes =
        [b"X-\xff: \xfe\r\n\t\xfd\r\n".as_slice(), RECEIVED.as_bytes(), b"Authentication-Results:\r\n\r\n"].concat();
    assert_eq!(own_domain(&bytes, "ada@example.test", "example.test", SERVER), None);
}
