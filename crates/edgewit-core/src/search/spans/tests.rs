use rstest::rstest;

use super::{Found, Of, Span, any, near};

/// Spans by their first position and the one after their last, each marked with its first position.
fn at(places: &[(u32, u32)]) -> Vec<Found<Vec<usize>>> {
    let places = places.iter();
    places
        .map(|&(start, end)| Found {
            start,
            end,
            marks: vec![usize::try_from(start).unwrap()],
        })
        .collect()
}

fn places(found: &[Found<Vec<usize>>]) -> Vec<(u32, u32)> {
    found.iter().map(|found| (found.start, found.end)).collect()
}

fn part(places: &[(u32, u32)]) -> Of<Vec<usize>> {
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
fn parts_in_order(#[case] parts: Vec<Of<Vec<usize>>>, #[case] expected: &[(u32, u32)]) {
    assert_eq!(places(&near(&parts)), expected);
}

#[test]
fn a_span_marks_the_words_of_all_its_parts() {
    let found = near(&[part(&[(0, 1)]), Of::Gap(1), part(&[(2, 3)])]);

    assert_eq!(found[0].marks, [0, 2]);
}

#[test]
fn one_of_several_is_in_order() {
    let found = any(vec![at(&[(4, 5), (1, 3)]), at(&[(1, 2)])]);

    assert_eq!(places(&found), [(1, 2), (1, 3), (4, 5)]);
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
