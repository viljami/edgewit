use rstest::rstest;

use super::{
    Span,
    found::{Found, Of, any, containing, first, ordered, unordered, within, without},
};

/// Spans by their first position and the one after their last, each marked with its first position.
fn at(places: &[(i32, i32)]) -> Vec<Found<Vec<usize>>> {
    let places = places.iter();
    places
        .map(|&(start, end)| Found {
            start,
            end,
            width: 0,
            marks: vec![usize::try_from(start).unwrap()],
        })
        .collect()
}

fn places(found: &[Found<Vec<usize>>]) -> Vec<(i32, i32)> {
    found.iter().map(|found| (found.start, found.end)).collect()
}

fn part(places: &[(i32, i32)]) -> Of<Vec<usize>> {
    Of::Found(at(places))
}

#[rstest]
#[case::side_by_side(vec![part(&[(0, 1), (4, 5)]), part(&[(1, 2), (6, 7)])], &[(0, 2)])]
#[case::apart(vec![part(&[(0, 1)]), part(&[(2, 3)])], &[])]
#[case::of_different_lengths(vec![part(&[(0, 1), (0, 2)]), part(&[(2, 3)])], &[(0, 3)])]
#[case::never_back(vec![part(&[(0, 2), (1, 2)]), part(&[(2, 3), (2, 4)])], &[(0, 3), (1, 3)])]
#[case::the_last_part_ends(vec![part(&[(0, 1), (5, 6)]), part(&[(1, 2)])], &[(0, 2)])]
#[case::over_a_gap(vec![part(&[(0, 1), (3, 4)]), Of::Gap(2), part(&[(3, 4), (5, 6)])], &[(0, 4)])]
#[case::a_gap_first(vec![Of::Gap(2), part(&[(1, 2), (3, 4), (3, 5)])], &[(1, 4)])]
#[case::a_gap_last(vec![part(&[(3, 4)]), Of::Gap(2)], &[(3, 6)])]
#[case::only_a_gap(vec![Of::Gap(2)], &[])]
#[case::nothing(vec![], &[])]
#[case::three(vec![part(&[(0, 1), (2, 3)]), part(&[(1, 2), (3, 4)]), part(&[(4, 5)])], &[(2, 5)])]
fn parts_in_order(#[case] parts: Vec<Of<Vec<usize>>>, #[case] expected: &[(i32, i32)]) {
    assert_eq!(places(&ordered(&parts, 0)), expected);
}

#[test]
fn a_span_marks_the_words_of_all_its_parts() {
    let found = ordered(&[part(&[(0, 1)]), Of::Gap(1), part(&[(2, 3)])], 0);

    assert_eq!(found[0].marks, [0, 2]);
}

#[test]
fn one_of_several_is_in_order() {
    let found = any(vec![at(&[(4, 5), (1, 3)]), at(&[(1, 2)])]);

    assert_eq!(places(&found), [(1, 2), (1, 3), (4, 5)]);
}

/// The width is what a score goes by: the words between the parts.
#[rstest]
#[case::none_between(0, &[])]
#[case::one_between(1, &[(0, 3, 1)])]
#[case::more_between(3, &[(0, 3, 1), (3, 8, 3)])]
fn parts_in_order_with_words_between(#[case] slop: i32, #[case] expected: &[(i32, i32, i32)]) {
    let found = ordered(&[part(&[(0, 1), (3, 4)]), part(&[(2, 3), (7, 8)])], slop);
    let found: Vec<_> = found
        .iter()
        .map(|at| (at.start, at.end, at.width))
        .collect();

    assert_eq!(found, expected);
}

#[rstest]
#[case::either_order(vec![at(&[(1, 2)]), at(&[(0, 1), (2, 3)])], 0, &[(0, 2), (1, 3)])]
#[case::over_each_other(vec![at(&[(0, 3)]), at(&[(1, 2)])], 0, &[(0, 3)])]
#[case::the_same_word_twice(vec![at(&[(4, 5)]), at(&[(4, 5)])], 0, &[(4, 5)])]
#[case::apart(vec![at(&[(0, 1)]), at(&[(3, 4)])], 1, &[])]
#[case::with_words_between(vec![at(&[(0, 1)]), at(&[(3, 4)])], 2, &[(0, 4)])]
#[case::one_is_nowhere(vec![at(&[(0, 1)]), at(&[])], 9, &[])]
// A long part that is left behind still counts as the end.
#[case::the_last_end_stays(vec![at(&[(0, 9), (1, 2)]), at(&[(2, 3), (4, 5)])], 9, &[(0, 9), (1, 9)])]
fn parts_in_any_order(
    #[case] parts: Vec<Vec<Found<Vec<usize>>>>,
    #[case] slop: i32,
    #[case] expected: &[(i32, i32)],
) {
    assert_eq!(places(&unordered(&parts, slop)), expected);
}

#[rstest]
#[case::over_one((0, 0), &[(0, 1), (3, 4), (6, 7)])]
#[case::before((1, 0), &[(0, 1), (3, 4)])]
#[case::side_by_side((0, 1), &[(0, 1), (3, 4), (6, 7)])]
#[case::after((0, 2), &[(0, 1), (6, 7)])]
#[case::far_after((0, 9), &[(6, 7)])]
fn spans_without_others(#[case] apart: (i32, i32), #[case] expected: &[(i32, i32)]) {
    let spans = at(&[(0, 1), (3, 4), (5, 6), (6, 7)]);

    assert_eq!(places(&without(spans, &at(&[(5, 6)]), apart)), expected);
}

#[test]
fn spans_that_are_over_early() {
    assert_eq!(
        places(&first(at(&[(0, 1), (0, 3), (2, 4)]), 3)),
        [(0, 1), (0, 3)]
    );
}

#[test]
fn spans_around_others() {
    let (big, little) = (at(&[(0, 3), (2, 5), (4, 9)]), at(&[(2, 3), (3, 4)]));

    assert_eq!(places(&containing(big.clone(), &little)), [(0, 3), (2, 5)]);
    let found = within(little, &big);
    assert_eq!(places(&found), [(2, 3), (3, 4)]);
    assert_eq!(found[1].marks, [3, 2]);
}

/// Lucene counts every word against `indices.query.bool.max_clause_count`, and each list by itself.
#[test]
fn clauses_of_a_span() {
    let word = || Span::Word("a".to_owned());
    let start = Span::Start {
        start: "a".to_owned(),
        max_expansions: 50,
    };
    let span = Span::Near(vec![
        word(),
        Span::Any(vec![word(), Span::Gap(1), start, word()]),
        word(),
    ]);

    assert_eq!(span.leaves(), 6);
    assert_eq!(span.longest(), 4);
    assert_eq!(word().longest(), 1);
}
