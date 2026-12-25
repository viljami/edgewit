use super::{SEPARATOR, State, Step, of, states};
use crate::analysis::{budget::Budget, token::Token};

fn step(positions: u32, text: &str) -> Step {
    let token = Token {
        text: text.to_owned(),
        ..Token::default()
    };
    (positions, token)
}

/// Two for each place, before the first word and after the last too, and two for each byte with one for its word.
#[test]
fn the_most_states() {
    assert_eq!(states(&[step(1, "abc"), step(3, "de")], 2), 7 * 2 + 7 + 5);
}

/// Each new set of states costs what it takes twice: as a name and in the queue.
#[test]
fn clearing_costs_the_sets_of_states() {
    let ways = of(&[step(1, "ab"), step(0, "ac")], 0, Some(SEPARATOR), true);
    let (mut budget, mut expected) = (Budget::default(), Budget::default());
    ways.cleared(100, &mut budget).unwrap();
    for size in [2, 1] {
        expected.spend(size * 2 * size_of::<State>());
    }
    assert_eq!(budget, expected);
}
