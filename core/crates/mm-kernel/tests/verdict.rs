//! What a verdict asks of you (`mm_kernel::verdict::Asks`): a message read as junk asks nothing, whatever the AI said
//! of it before it was.

use mm_kernel::verdict::Asks;

const NOTHING: Asks = Asks { needs_you: false, reply_worthy: false, commitment_worthy: false, safe_to_file: false };

#[test]
fn a_message_that_isnt_junk_asks_what_its_verdict_says() {
    assert_eq!(
        Asks::of(Some(4), Some("action-needed"), Some("Pay the invoice"), false),
        Asks { needs_you: true, reply_worthy: true, commitment_worthy: true, safe_to_file: false }
    );
    assert_eq!(
        Asks::of(Some(2), Some("info"), Some("Read it some day"), false),
        Asks { needs_you: true, ..NOTHING },
        "a next step alone needs you, and is worth no more"
    );
    assert_eq!(Asks::of(Some(1), Some("info"), Some(""), false), Asks { safe_to_file: true, ..NOTHING });
    assert_eq!(Asks::of(None, None, None, false), NOTHING, "one the AI hasn't read");
}

#[test]
fn a_message_read_as_junk_asks_nothing_whatever_its_verdict_says() {
    assert_eq!(Asks::of(Some(4), Some("action-needed"), Some("Pay the invoice"), true), NOTHING);
    assert_eq!(Asks::of(Some(1), Some("info"), Some(""), true), NOTHING);
}
