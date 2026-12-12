use rstest::rstest;

use super::*;

fn weight(length: i64) -> f32 {
    1.0 / (1.0 + i64_f32(length))
}

#[test]
fn an_exact_occurrence_weighs_one() {
    // "quick fox" in "quick fox": quick at 0, fox at 1.
    let freq = freq(&[(&[0], 0, 0), (&[1], 1, 1)], 2);
    assert!((freq - 1.0).abs() < f32::EPSILON);
}

#[rstest]
#[case::one_word_between(&[0], &[2], 1)]
#[case::swapped(&[1], &[0], 2)]
fn moves_within_slop_weigh_by_length(
    #[case] first: &[u32],
    #[case] second: &[u32],
    #[case] length: i64,
) {
    let found = freq(&[(first, 0, 0), (second, 1, 1)], 2);
    assert_eq!(found.to_bits(), weight(length).to_bits());
}

#[test]
fn occurrences_beyond_slop_do_not_count() {
    assert_eq!(freq(&[(&[0], 0, 0), (&[5], 1, 1)], 2).to_bits(), 0);
}

#[test]
fn each_occurrence_adds_its_weight() {
    // "a b" in "a b x a x b": an exact match, then one with a word between.
    let found = freq(&[(&[0, 3], 0, 0), (&[1, 5], 1, 1)], 1);
    assert_eq!(found.to_bits(), (weight(0) + weight(1)).to_bits());
}

#[test]
fn a_repeated_term_needs_as_many_positions() {
    // "fox fox" with slop: one fox in the document is not enough, two are.
    assert_eq!(freq(&[(&[3], 0, 0), (&[3], 1, 0)], 2).to_bits(), 0);
    let found = freq(&[(&[3, 5], 0, 0), (&[3, 5], 1, 0)], 2);
    assert_eq!(found.to_bits(), weight(1).to_bits());
}
