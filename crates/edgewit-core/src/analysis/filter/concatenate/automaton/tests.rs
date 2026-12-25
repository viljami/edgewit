//! What the automaton says of small graphs. What it makes of texts is in the tests of the filter.

use rstest::rstest;

use super::{Automaton, Unclear};
use crate::analysis::budget::Budget;

/// The states of `edges`, which end at the last one.
fn automaton(edges: &[(usize, u8, usize)]) -> Automaton {
    let mut found = Automaton::default();
    let last = edges.iter().map(|(_, _, to)| *to).max().unwrap_or(0);
    for _ in 0..=last {
        found.state();
    }
    for (from, byte, to) in edges {
        found.lead(*from, *byte, *to);
    }
    found.end_at(last);
    found
}

fn texts(ways: &Automaton) -> Vec<String> {
    let mut found = Vec::new();
    ways.each_text(|text| {
        found.push(String::from_utf8(text.to_vec()).unwrap());
        true
    });
    found
}

/// `ab`, `ac` and `bc`, with two ways from the start for `a`.
fn two_ways() -> Automaton {
    automaton(&[
        (0, b'a', 1),
        (0, b'a', 2),
        (0, b'b', 2),
        (1, b'b', 3),
        (2, b'c', 3),
    ])
}

/// Neighbouring bytes to one state are one transition.
#[rstest]
#[case::none(&[], 0)]
#[case::alone(&[(0, b'a', 1)], 1)]
#[case::the_same_twice(&[(0, b'a', 1), (0, b'a', 1)], 1)]
#[case::neighbours(&[(0, b'b', 1), (0, b'a', 1), (0, b'c', 1)], 1)]
#[case::a_gap(&[(0, b'a', 1), (0, b'c', 1)], 2)]
#[case::to_two_states(&[(0, b'a', 1), (0, b'b', 2)], 2)]
#[case::from_two_states(&[(0, b'a', 1), (1, b'b', 2)], 2)]
#[case::the_first_byte(&[(0, 0, 1), (0, 1, 1)], 1)]
fn transitions_as_lucene_counts_them(
    #[case] edges: &[(usize, u8, usize)],
    #[case] expected: usize,
) {
    assert_eq!(automaton(edges).transitions(), expected);
}

#[test]
fn a_state_does_what_another_does() {
    let mut ways = automaton(&[(0, b'b', 1), (1, b'a', 2), (1, b'b', 1), (1, b'c', 2)]);
    ways.join(0, 1);
    assert_eq!(ways.leading_from(0), [(b'a', 2), (b'b', 1), (b'c', 2)]);
    assert!(!ways.is_end(0));
    ways.join(1, 2);
    assert!(ways.is_end(1));
    ways.join(2, 0);
    assert!(ways.is_end(2));
}

/// The sets of states count five: the start, both ways of `a`, the one of `b`, and the end.
#[test]
fn one_way_to_each_text() {
    let ways = two_ways().clear(6, &mut Budget::default()).unwrap();
    assert_eq!(texts(&ways), ["ab", "ac", "bc"]);
    assert_eq!((ways.states(), ways.transitions()), (4, 4));
    let error = two_ways().clear(5, &mut Budget::default());
    assert_eq!(error, Err((two_ways(), Unclear::TooComplex)));
}

/// One that is clear takes no effort, and stays as it is.
#[test]
fn a_clear_one_stays() {
    let ways = automaton(&[(0, b'a', 1), (1, b'a', 2), (0, b'b', 2)]);
    let budget = &mut Budget::default();
    assert_eq!(ways.clone().clear(-10, budget), Ok(ways));
    assert_eq!(*budget, Budget::default());
}

#[test]
fn sets_of_states_take_from_the_budget() {
    let budget = &mut Budget::default();
    while budget.spend(1000) {}
    let error = two_ways().clear(1000, budget);
    assert_eq!(error, Err((two_ways(), Unclear::TooLong)));
}

/// A text comes after those that go on from it, and a way that ends nowhere gives none.
#[test]
fn the_order_of_texts() {
    let mut ways = automaton(&[
        (0, b'b', 4),
        (0, b'a', 1),
        (1, b'b', 4),
        (1, b'a', 4),
        (0, b'c', 2),
        (2, b'c', 3),
        (0, 0, 4),
    ]);
    ways.end_at(1);
    assert_eq!(texts(&ways), ["\0", "aa", "ab", "a", "b"]);
    let mut first = Vec::new();
    ways.each_text(|text| {
        first.push(text.to_vec());
        first.len() < 2
    });
    assert_eq!(first, [b"\0".to_vec(), b"aa".to_vec()]);
}

/// Each way out of these comes to nothing, and there are more than could be tried.
#[test]
fn ways_that_end_nowhere_are_not_tried() {
    let steps = (0..100).flat_map(|state| [(state, b'a', state + 1), (state, b'b', state + 1)]);
    let mut ways = automaton(&steps.collect::<Vec<_>>());
    ways.state();
    ways.ends[100] = false;
    ways.lead(0, b'c', 101);
    ways.end_at(101);
    assert_eq!(texts(&ways), ["c"]);
}
