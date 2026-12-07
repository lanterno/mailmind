//! The classifier: a message's bucket, how sure it is and why. Every expected value here is the one in a database the
//! Python app wrote, but where a test says what a pattern keeps out.

use std::sync::LazyLock;

use mm_curation::classifier::{Bucket, by_rule, classify, is_junk, looks_human};
use mm_curation::rules::RuleSets;

fn sets(keep_senders: &[&str], block_senders: &[&str], keep_domains: &[&str], block_domains: &[&str]) -> RuleSets {
    let owned = |list: &[&str]| list.iter().map(|entry| entry.to_string()).collect::<Vec<_>>();
    RuleSets::new(owned(keep_senders), owned(block_senders), owned(keep_domains), owned(block_domains))
}

static NONE: LazyLock<RuleSets> = LazyLock::new(RuleSets::default);

/// A rule book of one kept domain and one blocked.
static UNIT: LazyLock<RuleSets> = LazyLock::new(|| sets(&[], &[], &["work-example.test"], &["spam-platform.test"]));

/// A rule book where every scope disagrees with another.
static PRECEDENCE: LazyLock<RuleSets> = LazyLock::new(|| {
    sets(
        &["both@rules.example.test"],
        &["both@rules.example.test", "noreply@kept.example.test"],
        &["kept.example.test", "dual.example.test"],
        &["dual.example.test", "blocked.example.test"],
    )
});

/// A keep rule for each address `a_sender_rule_names_the_address_lower_cased` sends, stripped and lower-cased.
static ADDRESSES: LazyLock<RuleSets> = LazyLock::new(|| {
    sets(
        &[
            "lin@studio.example.test",
            "lin@example.test",
            "ada@example.test",
            "\u{3b1}\u{3c2}@example.test",
            "\u{3c3}\u{3b1}@example.test",
            "\u{3c3}@example.test",
            "\u{3b1}\u{301}\u{3c2}@example.test",
            "\u{3b1}'\u{3c2}@example.test",
            "\u{3b1}\u{3c3}\u{a7cf}@example.test",
            "\u{3b1}\u{3c3}\u{345}\u{3b1}@example.test",
            "\u{a7cf}@example.test",
            "i\u{307}nfo@example.test",
            "ki\u{307}i@example.test",
            "\u{df}@example.test",
        ],
        &[],
        &[],
        &[],
    )
});

static EMPTY_DOMAIN: LazyLock<RuleSets> = LazyLock::new(|| sets(&[], &[], &[""], &[]));

fn said(from_addr: &str, subject: &str, from_name: &str, has_list_unsub: bool, rules: &RuleSets) -> [String; 3] {
    let verdict = classify(from_addr, subject, from_name, has_list_unsub, rules);
    [verdict.bucket.name().to_string(), verdict.confidence.name().to_string(), verdict.reason.into_owned()]
}

#[test]
fn the_unit_suites_cases() {
    assert_eq!(
        said("teamlead@work-example.test", "Re: the roadmap", "", false, &UNIT),
        ["personal/protected", "high", "kept by rule (domain)"]
    );
    assert_eq!(
        said("billing@work-example.test", "Invoice #42", "", false, &UNIT),
        ["personal/protected", "high", "kept by rule (domain)"]
    );
    assert_eq!(
        said("noreply@spam-platform.test", "anything at all", "", false, &UNIT),
        ["blocked", "high", "blocked by rule (domain)"]
    );
    assert_eq!(
        said("x@mail.spam-platform.test", "report", "", false, &UNIT),
        ["blocked", "high", "blocked by rule (domain)"]
    );
    assert_eq!(
        said("info@email.eventsco.example", "New events near you", "", false, &UNIT),
        ["newsletters/marketing", "med", "bulk sub-domain (email.)"]
    );
    assert_eq!(
        said("newsletters@somesite.org", "Daily reminder", "", false, &UNIT),
        ["newsletters/marketing", "med", "marketing role address (newsletters@)"]
    );
    assert_eq!(
        said("digest@mail.bigbrand.example", "This week", "", false, &UNIT),
        ["newsletters/marketing", "med", "bulk sub-domain (mail.)"]
    );
    assert_eq!(
        said("namaste@studio.example", "Class schedule", "", true, &UNIT),
        ["newsletters/marketing", "high", "List-Unsubscribe header"]
    );
    assert_eq!(
        said("promo@store.example", "50% off", "", false, &UNIT),
        ["newsletters/marketing", "med", "marketing role address (promo@)"]
    );
    assert_eq!(
        said("x@sendgrid.net", "anything", "", false, &UNIT),
        ["newsletters/marketing", "high", "bulk email-service-provider domain"]
    );
    assert_eq!(
        said("info@smallco.example", "New private message", "", false, &UNIT),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("hello@startup.example", "Re: our call", "", false, &UNIT),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("scammer@gmail.com", "Turn $1.50 into a million!!!", "", false, &UNIT),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("fraudster@gmail.com", "CONTACT WESTERN UNION PAYMENT OFFICE", "", false, &UNIT),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("mlmguy@gmail.com", "\" Matrixforall \" Team Build", "", false, &UNIT),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("news@info.somecharity.org", "Crisis: 14 millions de personnes", "", false, &UNIT),
        ["newsletters/marketing", "med", "bulk sub-domain (info.)"]
    );
    assert_eq!(
        said("no-reply@send.somefintech.example", "You can now get paid globally", "", false, &UNIT),
        ["newsletters/marketing", "med", "bulk sub-domain (send.)"]
    );
    assert_eq!(
        said("news@e.foo.example", "Looking for a Specialist", "", false, &UNIT),
        ["newsletters/marketing", "med", "bulk sub-domain (e.)"]
    );
    assert_eq!(
        said("failed-payments@mail.acme.example", "your payment was unsuccessful", "", false, &UNIT),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("invoice+statements@mail.acme.example", "Your receipt", "", false, &UNIT),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("no-reply@impots.gouv.fr", "avis d'imposition", "", false, &UNIT),
        ["personal/protected", "high", "government/education/medical/financial domain"]
    );
    assert_eq!(
        said("prof@stanford.edu", "seminar invite", "", false, &UNIT),
        ["personal/protected", "high", "government/education/medical/financial domain"]
    );
    assert_eq!(
        said("portal@myclinic-health.example", "your appointment", "", false, &UNIT),
        ["personal/protected", "high", "government/education/medical/financial domain"]
    );
    assert_eq!(
        said("alice.smith@gmail.com", "lunch tomorrow?", "", false, &UNIT),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("bob.jones@randomcorp.example", "Re: our meeting notes", "", false, &UNIT),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("no-reply@rideshare.example", "Your trip receipt is ready", "", false, &UNIT),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("no-reply@widgets.example", "Your account activity", "", false, &UNIT),
        ["automated-notifications", "med", "no-reply / notification address"]
    );
    assert_eq!(
        said(
            "user@example.test",
            "\u{65b0}\u{5e74}\u{5feb}\u{4e50} \u{1f389} \u{437}\u{434}\u{440}\u{430}\u{432}\u{435}\u{439}",
            "",
            false,
            &UNIT
        ),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
}

#[test]
fn rules_come_first_in_their_order() {
    assert_eq!(
        said("both@rules.example.test", "hi", "", false, &PRECEDENCE),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("noreply@kept.example.test", "hi", "", false, &PRECEDENCE),
        ["blocked", "high", "blocked by rule (sender)"]
    );
    assert_eq!(
        said("x@dual.example.test", "hi", "", false, &PRECEDENCE),
        ["personal/protected", "high", "kept by rule (domain)"]
    );
    assert_eq!(
        said("x@sub.kept.example.test", "You have won the lottery", "", false, &PRECEDENCE),
        ["personal/protected", "high", "kept by rule (domain)"]
    );
    assert_eq!(
        said("winner@blocked.example.test", "hi", "", false, &PRECEDENCE),
        ["blocked", "high", "blocked by rule (domain)"]
    );
    assert_eq!(
        said("x@notkept.example.test", "hi", "", false, &PRECEDENCE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("records@example.gov", "You have won the lottery", "", false, &PRECEDENCE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("ops@bank.example.test", "Your invoice", "", false, &PRECEDENCE),
        ["personal/protected", "high", "government/education/medical/financial domain"]
    );
    assert_eq!(
        said("news@bank.example.test", "Rates", "", false, &PRECEDENCE),
        ["newsletters/marketing", "med", "marketing role address (news@)"]
    );
    assert_eq!(
        said("billing@studio.example.test", "hi", "", true, &PRECEDENCE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@studio.example.test", "Re: lunch", "", true, &PRECEDENCE),
        ["other/personal-ish", "med", "a person's reply in a list thread"]
    );
    assert_eq!(
        said("lin@sendgrid.example.test", "Re: lunch", "", false, &PRECEDENCE),
        ["newsletters/marketing", "high", "bulk email-service-provider domain"]
    );
    assert_eq!(
        said("lin@e.studio.example.test", "Re: lunch", "", false, &PRECEDENCE),
        ["newsletters/marketing", "med", "bulk sub-domain (e.)"]
    );
    assert_eq!(
        said("marketing@studio.example.test", "Re: your quote", "", false, &PRECEDENCE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("no-reply@studio.example.test", "Re: your quote", "", false, &PRECEDENCE),
        ["automated-notifications", "med", "no-reply / notification address"]
    );
    assert_eq!(
        said("lin@studio.example.test", "AW: Termin", "", false, &PRECEDENCE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("lin@studio.example.test", "R\u{e9}f: devis", "", false, &PRECEDENCE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("marketing@studio.example.test", "Spring range", "", false, &PRECEDENCE),
        ["newsletters/marketing", "med", "marketing role address (marketing@)"]
    );
    assert_eq!(
        said("news@gmail.com", "hello", "", false, &PRECEDENCE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("alerts@studio.example.test", "Login", "", false, &PRECEDENCE),
        ["automated-notifications", "med", "no-reply / notification address"]
    );
    assert_eq!(
        said("lin.example@gmail.com", "hi", "", false, &PRECEDENCE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("make.example@gmail.com", "make money now", "", false, &PRECEDENCE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("deals@example.tk", "make money now", "", false, &PRECEDENCE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("lin@studio.example.test", "make money now", "", false, &PRECEDENCE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@msg.example.test", "Lunch on Thursday?", "", false, &PRECEDENCE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@studio.sg", "Lunch on Thursday?", "", false, &PRECEDENCE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("deals@sg.example.test", "Lunch on Thursday?", "", false, &PRECEDENCE),
        ["newsletters/marketing", "high", "bulk email-service-provider domain"]
    );
}

#[test]
fn medi_is_medical_but_media_and_medium_are_not() {
    // Kept out: media and medium, which `medi` at a word's start alone would take for medical, their mail never junk.
    const PROTECTED: [&str; 3] = ["personal/protected", "high", "government/education/medical/financial domain"];
    const NOTIFIED: [&str; 3] = ["automated-notifications", "med", "no-reply / notification address"];
    assert_eq!(said("noreply@medium.example", "Your weekly digest", "", false, &NONE), NOTIFIED);
    assert_eq!(said("alerts@mediaplayer.example", "Your weekly digest", "", false, &NONE), NOTIFIED);
    assert_eq!(said("noreply@mediums.example", "hi", "", false, &NONE), NOTIFIED);
    assert_eq!(said("noreply@medical.example", "hi", "", false, &NONE), PROTECTED);
    assert_eq!(said("noreply@x.medi", "hi", "", false, &NONE), PROTECTED);
    assert_eq!(said("noreply@x.mediu", "hi", "", false, &NONE), PROTECTED);
    assert_eq!(said("noreply@mediu-m.example", "hi", "", false, &NONE), PROTECTED);
}

#[test]
fn wise_com_and_stripe_com_are_whole_labels() {
    // Kept out: likewise.com, which ends like wise.com, and pinstripe.com, which ends like stripe.com.
    const PROTECTED: [&str; 3] = ["personal/protected", "high", "government/education/medical/financial domain"];
    const UNCLASSIFIED: [&str; 3] = ["other/personal-ish", "low", "unclassified \u{2014} review"];
    for domain in ["wise.com", "x.wise.com", "wise.com.au", "stripe.com", "x.stripe.com", "WISE.COM"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), PROTECTED, "{domain}");
    }
    for domain in ["likewise.com", "wise.company", "x-wise.com.example", "pinstripe.com", "stripe.com.example"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), UNCLASSIFIED, "{domain}");
    }
}

#[test]
fn no_hospitality_is_a_hospital_and_no_revolution_is_revolut() {
    // Kept out: the longer words that hold `hospital` and `revolut`.
    const PROTECTED: [&str; 3] = ["personal/protected", "high", "government/education/medical/financial domain"];
    const UNCLASSIFIED: [&str; 3] = ["other/personal-ish", "low", "unclassified \u{2014} review"];
    for domain in ["cityhospital.example", "x.hospital", "x.hospitali", "x.hospitalit", "hospitalitx.example"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), PROTECTED, "{domain}");
    }
    for domain in ["revolut.com", "x.revolut", "revolut-business.example"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), PROTECTED, "{domain}");
    }
    for domain in ["grand-hospitality.example", "HOSPITALITY.example", "revolution.example", "revolut_x.example"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), UNCLASSIFIED, "{domain}");
    }
}

#[test]
fn a_matrix_counts_glued_into_a_name_and_a_cycler_where_a_word_starts() {
    // Kept out: `matrix` and `cycler` anywhere at all, which would make a person's word fraud.
    const SPAM: [&str; 3] = ["spam/scam", "high", "fraud/MLM pattern"];
    const PERSON: [&str; 3] = ["other/personal-ish", "med", "person on a personal mailbox"];
    for subject in ["Matrixforall", "the CashMatrix", "matrix_plan", "matrix2", "2matrix", "Cycler", "1-up cycler"] {
        assert_eq!(said("lin@gmail.com", subject, "", false, &NONE), SPAM, "{subject}");
    }
    for subject in ["Join our Matrix room", "matrix", "the matrix\u{301}", "a recycler", "bicycler", "_cycler"] {
        assert_eq!(said("lin@gmail.com", subject, "", false, &NONE), PERSON, "{subject}");
    }
    // The name is read too.
    assert_eq!(said("lin@gmail.com", "hi", "Matrix4All", false, &NONE), SPAM);
}

#[test]
fn a_weak_phrase_counts_where_a_word_starts() {
    // Kept out: each phrase inside a longer word.
    const SPAM: [&str; 3] = ["spam/scam", "high", "fraud/MLM pattern"];
    const PERSON: [&str; 3] = ["other/personal-ish", "med", "person on a personal mailbox"];
    for subject in ["get paid", "(earn $5)", "-be your own boss"] {
        assert_eq!(said("lin@gmail.com", subject, "", false, &NONE), SPAM, "{subject:?}");
    }
    for subject in [
        "_maybe your own boss",
        "\u{b2}work from home",
        "nonprofit system",
        "budget paid",
        "learn 5 chords",
        "ongoing viral",
        "insurgent transfer",
        "urgent\u{a}transfer",
        "urgenttransfer",
        "$40 per weekend",
        "$40 a day_",
    ] {
        assert_eq!(said("lin@gmail.com", subject, "", false, &NONE), PERSON, "{subject:?}");
    }
    assert_eq!(
        said("lin@gmail.com", "urgent refund", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    // What comes before the word is one character `.` takes: no line feed, and a mark isn't part of a word.
    for subject in [
        "urgent: transfer",
        "urgent\u{d}fund",
        "urgent\u{301}fund",
        "urgent 1234567890123 transfer",
        "$40 per week\u{301}",
        "$40 per week!",
    ] {
        assert_eq!(said("lin@gmail.com", subject, "", false, &NONE), SPAM, "{subject:?}");
    }
    assert_eq!(said("lin@gmail.com", "urgent 12345678901234 transfer", "", false, &NONE), PERSON);
}

#[test]
fn ck_page_is_whole_labels() {
    // Kept out: the marker inside nick.page, a person's domain.
    const BULK: [&str; 3] = ["newsletters/marketing", "high", "bulk email-service-provider domain"];
    const UNCLASSIFIED: [&str; 3] = ["other/personal-ish", "low", "unclassified \u{2014} review"];
    for domain in ["ck.page", "x.ck.page", "ck.page.example", "x.CK.Page"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), BULK, "{domain}");
    }
    for domain in ["nick.page", "x.ck.pages", "ck.pagex.example", "x-ck.page"] {
        assert_eq!(said(&format!("lin@{domain}"), "hi", "", false, &NONE), UNCLASSIFIED, "{domain}");
    }
}

#[test]
fn an_address_is_read_lower_cased_and_stripped() {
    assert_eq!(
        said("  Lin@Studio.Example.Test\u{9}", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("\u{1c}lin@example.test\u{1f}", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(said("nobody", "hi", "", false, &NONE), ["other/personal-ish", "low", "unclassified \u{2014} review"]);
    assert_eq!(
        said("a@b@c.example.test", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(said("", "", "", false, &NONE), ["other/personal-ish", "low", "unclassified \u{2014} review"]);
}

#[test]
fn a_sender_rule_names_the_address_lower_cased() {
    assert_eq!(
        said("  Lin@Studio.Example.Test\u{9}", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{1c}lin@example.test\u{1f}", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{3000}Ada@Example.Test\u{85}", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    // A capital sigma that ends a word lowers to a final sigma.
    assert_eq!(
        said("\u{391}\u{3a3}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{3a3}\u{391}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{3a3}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{391}\u{301}\u{3a3}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{391}'\u{3a3}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    // U+A7CE is a capital letter (Unicode 17): it lowers to U+A7CF, and the sigma before it doesn't end the word.
    assert_eq!(
        said("\u{391}\u{3a3}\u{a7ce}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{391}\u{3a3}\u{345}\u{391}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{a7ce}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{130}nfo@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{212a}\u{130}I@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
    assert_eq!(
        said("\u{1e9e}@example.test", "hi", "", false, &ADDRESSES),
        ["personal/protected", "high", "kept by rule (sender)"]
    );
}

#[test]
fn a_sender_rule_names_only_the_address_whose_8_bit_bytes_it_was_made_from() {
    // Two senders whose From differs only in a byte that isn't UTF-8, as a sync reads them: a rule kept from one's
    // address keeps it, in either case, and not the other.
    let from = |header: &[u8]| mm_content::mime::fields(&[b"From: ".as_slice(), header, b"\r\n\r\n"].concat());
    let kept = from(b"<caf\xe9@example.test>").from_addr;
    let rules = sets(&[&kept], &[], &[], &[]);
    let said_of = |header: &[u8]| {
        let fields = from(header);
        said(&fields.from_addr, "hi", &fields.from_name, false, &rules)
    };
    assert_eq!(said_of(b"<caf\xe9@example.test>"), ["personal/protected", "high", "kept by rule (sender)"]);
    assert_eq!(said_of(b"<CAF\xc9@example.test>"), ["personal/protected", "high", "kept by rule (sender)"]);
    assert_ne!(said_of(b"<caf\xea@example.test>")[2], "kept by rule (sender)");
    assert_ne!(said_of(b"<caf\x80@example.test>")[2], "kept by rule (sender)");
}

#[test]
fn an_empty_domain_rule_covers_what_has_no_domain() {
    // An address without a domain has the empty one.
    assert_eq!(said("nobody", "hi", "", false, &EMPTY_DOMAIN), ["personal/protected", "high", "kept by rule (domain)"]);
    assert_eq!(
        said("lin@example.test.", "hi", "", false, &EMPTY_DOMAIN),
        ["personal/protected", "high", "kept by rule (domain)"]
    );
    assert_eq!(
        said("lin@example.test", "hi", "", false, &EMPTY_DOMAIN),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
}

#[test]
fn a_word_is_letters_numbers_and_underscores() {
    // A mark isn't a word's character, so a word ends before one.
    assert_eq!(
        said("lin@example.test", "Your refund\u{301}", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "\u{301}refund", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    // Nor is connector punctuation, but `_` is.
    assert_eq!(
        said("lin@example.test", "refund\u{203f}", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "refund_", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    // A superscript digit and a Roman numeral are.
    assert_eq!(
        said("lin@example.test", "\u{b2}refund", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "refund\u{2160}", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "refunds", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "Order #123", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    // `order #` wants no word right after the sign, so an order number written with a space is a receipt too.
    // `order no.` still wants a word after it.
    for subject in ["Order # 123", "order #: 5", "Your order #", "order #\u{301}"] {
        assert_eq!(
            said("lin@example.test", subject, "", false, &NONE),
            ["receipts/transactional", "med", "transactional/receipt signal"],
            "{subject:?}"
        );
    }
    assert_eq!(
        said("no-reply@shop.example", "Your Order # 123", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "reorder #5", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "order no. 5", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "order no.5", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "order nob", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "penis enlargement pills", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    // No cialis inside a word.
    assert_eq!(
        said("lin@example.test", "specialist", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(said("lin@example.test", "cialis\u{301}", "", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    assert_eq!(said("lin@gmail.com", "100 euros now!!!", "", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    assert_eq!(
        said("lin@gmail.com", "100 eurosx now!!!", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("lin@gmail.com", "PROFIT\u{b2} TODAY", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("lin@gmail.com", "PROFIT\u{301} TODAY", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
}

#[test]
fn ignoring_case_takes_each_letter_that_maps_to_the_one_asked() {
    // `i` matches a dotted capital I and a dotless small i, `s` a long s, and `k` the Kelvin sign.
    assert_eq!(
        said("lin@example.test", "RECE\u{130}PT", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "rece\u{131}pt", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "has \u{17f}hipped", "", false, &NONE),
        ["receipts/transactional", "med", "transactional/receipt signal"]
    );
    assert_eq!(
        said("lin@example.test", "next of \u{212a}in", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(
        said("lin@example.test", "R\u{c9}F: devis", "", false, &NONE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(said("lin@example.test", "INHERITANCE", "", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    assert_eq!(
        said("x@tax.gov.\u{131}t", "hi", "", false, &NONE),
        ["personal/protected", "high", "government/education/medical/financial domain"]
    );
    // Lower-cased, a dotted capital I is `i` and a combining dot, so this domain isn't info's.
    assert_eq!(
        said("x@\u{130}nfo.example.test", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("lin@example.test", "Not\u{131}fy", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("not\u{131}fy@example.test", "hi", "", false, &NONE),
        ["automated-notifications", "med", "no-reply / notification address"]
    );
}

#[test]
fn whitespace_is_unicodes_and_the_four_separators() {
    assert_eq!(said("lin@gmail.com", "$5\u{1c}a day", "", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    assert_eq!(
        said("lin@gmail.com", "$5\u{3000}a\u{2003}day", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    // A zero-width space isn't whitespace.
    assert_eq!(
        said("lin@gmail.com", "$5\u{200b}a day", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("lin@example.test", "\u{1f}Re: lunch", "", false, &NONE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    assert_eq!(
        said("lin@example.test", "\u{85}RE\u{a0}: lunch", "", false, &NONE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
    // An Arabic-Indic digit is a digit.
    assert_eq!(
        said("lin@gmail.com", "earn $\u{663} now", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(said("lin@gmail.com", "50 % a day", "", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    // `.` stops at a line feed, and nowhere else.
    assert_eq!(
        said("lin@gmail.com", "risk-free\u{a}returns", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("lin@gmail.com", "risk-free\u{d}returns", "", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
}

#[test]
fn a_persons_reply_in_a_list_thread_is_no_mailing() {
    // A reply or a forward from a person, in a group's thread that carries the list's headers.
    for subject in ["Re: Saturday's ride", "Fwd: the minutes", "AW: Termin", "  re : quilt show"] {
        assert_eq!(
            said("lin.mori@studio.example.test", subject, "Lin Mori", true, &NONE),
            ["other/personal-ish", "med", "a person's reply in a list thread"],
            "{subject}"
        );
    }
    // The list's own mail, a role's reply, a reply's look on a mailing and fraud stay what they were.
    assert_eq!(
        said("lin.mori@studio.example.test", "Saturday's ride", "", true, &NONE),
        ["newsletters/marketing", "high", "List-Unsubscribe header"]
    );
    assert_eq!(
        said("news@loom.example.test", "Re: your cart", "", true, &NONE),
        ["newsletters/marketing", "high", "List-Unsubscribe header"]
    );
    assert_eq!(
        said("no-reply@loom.example.test", "Re: your order", "", true, &NONE),
        ["newsletters/marketing", "high", "List-Unsubscribe header"]
    );
    assert_eq!(
        said("0123456789abcdef@loom.example.test", "Re: hi", "", true, &NONE),
        ["newsletters/marketing", "high", "List-Unsubscribe header"]
    );
    assert_eq!(
        said("lin.mori@gmail.com", "Re: you have won the lottery", "", true, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    // With no list header, a reply reads as it always did.
    assert_eq!(
        said("lin.mori@studio.example.test", "Re: lunch", "", false, &NONE),
        ["other/personal-ish", "high", "reply/forward in an active thread"]
    );
}

#[test]
fn the_subject_and_the_name_are_read_together() {
    assert_eq!(
        said("lin@example.test", "you have", "won it", false, &NONE),
        ["spam/scam", "high", "fraud/MLM pattern"]
    );
    assert_eq!(said("lin@gmail.com", "make", "money", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
    assert_eq!(said("lin@gmail.com", "hi", "Make Money", false, &NONE), ["spam/scam", "high", "fraud/MLM pattern"]);
}

#[test]
fn a_person_on_free_mail() {
    assert_eq!(
        said("lin2@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("li22@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    // A superscript digit and a circled one count as digits.
    assert_eq!(
        said("l\u{b2}\u{b2}@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("ab\u{2460}\u{2460}\u{2460}@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("ab\u{663}\u{663}\u{663}@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("0123456789ab@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("0123456789a@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("abcdefghijklmnopqr@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("abcdefghijklmnopq@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("\u{e9}l\u{e8}ve@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "med", "person on a personal mailbox"]
    );
    assert_eq!(
        said("\u{e9}\u{e8}@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("noreplyjo@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
    assert_eq!(
        said("jo.newsom@gmail.com", "hi", "", false, &NONE),
        ["other/personal-ish", "low", "unclassified \u{2014} review"]
    );
}

#[test]
fn which_local_parts_look_human() {
    for (local, human) in [
        (None, false),
        (Some(""), false),
        (Some("lin"), true),
        (Some("lin2"), true),
        (Some("li22"), true),
        (Some("l\u{b2}\u{b2}"), false),
        (Some("ab\u{2460}\u{2460}\u{2460}"), false),
        (Some("info"), false),
        (Some("noreply.lin"), false),
        (Some("lin.newsom"), false),
        (Some("0123456789ab"), false),
        (Some("abcdefghijklmnopqr"), false),
        (Some("LIN"), false),
        (Some("\u{e9}l\u{e8}ve"), true),
        (Some("\u{e9}\u{e8}"), false),
        (Some("Lin"), true),
    ] {
        assert_eq!(looks_human(local), human, "{local:?}");
    }
}

#[test]
fn junk_is_spam_blocked_marketing_and_notifications() {
    let junk: Vec<_> = Bucket::ALL.into_iter().filter(|b| is_junk(Some(b.name()))).map(Bucket::name).collect();
    assert_eq!(junk, ["spam/scam", "blocked", "newsletters/marketing", "automated-notifications"]);
    assert!(!is_junk(None) && !is_junk(Some("")) && !is_junk(Some("Spam/Scam")));
}

#[test]
fn a_reason_says_when_a_rule_decided() {
    assert!(by_rule(Some("kept by rule (sender)")) && by_rule(Some("blocked by rule (domain)")));
    assert!(!by_rule(Some("List-Unsubscribe header")) && !by_rule(Some("")) && !by_rule(None));
}
