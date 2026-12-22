//! Where a search holds the copy open in the reader once it no longer finds it (`search::holding`).

use mm_discovery::search::holding;

/// The copy open, and another of the same message.
const OPEN: i64 = 5;
const TWIN: i64 = 50;

#[test]
fn a_copy_no_longer_found_stands_after_what_stood_before_it() {
    assert_eq!(holding(vec![3, 4, 6, 7], &[3, 4, OPEN, 6, 7], &[OPEN]), (vec![3, 4, OPEN, 6, 7], Some(OPEN)));
    // What came since stands above, and what stood before it may have gone.
    assert_eq!(holding(vec![9, 3, 6], &[3, 4, OPEN, 6, 7], &[OPEN]), (vec![9, 3, OPEN, 6], Some(OPEN)));
    assert_eq!(holding(vec![6, 7], &[3, 4, OPEN, 6, 7], &[OPEN]), (vec![OPEN, 6, 7], Some(OPEN)));
    assert_eq!(holding(Vec::new(), &[OPEN], &[OPEN]), (vec![OPEN], Some(OPEN)), "the last result, read");
}

#[test]
fn another_copy_found_in_its_place_is_not_a_second_result() {
    assert_eq!(holding(vec![3, TWIN, 6], &[3, OPEN, 6], &[OPEN, TWIN]), (vec![3, OPEN, 6], Some(OPEN)));
}

#[test]
fn a_copy_still_found_never_among_the_results_or_gone_leaves_them_as_they_are() {
    assert_eq!(holding(vec![3, OPEN, 6], &[3, OPEN, 6], &[OPEN, TWIN]), (vec![3, OPEN, 6], None));
    assert_eq!(holding(vec![3, 6], &[3, 6], &[OPEN]), (vec![3, 6], None));
    assert_eq!(holding(vec![3, 6], &[3, OPEN, 6], &[]), (vec![3, 6], None));
}
