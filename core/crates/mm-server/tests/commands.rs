//! The contract's commands name their closed sets as the use cases that run them check them: a verb, a mark or a
//! preset the contract offers is one the server takes, and none it takes is missing from the contract.

use mm_app::{Filing, Flag, Preset};

#[test]
fn the_contracts_filing_verbs_marks_and_presets_are_the_use_cases() {
    let words = |all: &[&'static str]| all.to_vec();
    assert_eq!(Filing::ALL.map(Filing::word).to_vec(), words(&mm_mailbox::filing::FILING_VERBS));
    assert_eq!(Flag::ALL.map(Flag::word).to_vec(), words(&mm_mailbox::filing::FLAG_NAMES));
    assert_eq!(Preset::ALL.map(Preset::word).to_vec(), words(&mm_attention::snoozing::PRESETS));
}
