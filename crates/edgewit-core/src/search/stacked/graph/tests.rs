use rstest::rstest;

use super::Graph;
use crate::analysis::Token;

/// Words by their positions and how many each spans.
fn graph(words: &[(u32, u32)]) -> Graph {
    let tokens = words.iter().map(|&(position, length)| Token {
        text: String::new(),
        position,
        start: 0,
        end: 0,
        kind: "word",
        length,
        keyword: false,
    });
    Graph::of(&tokens.collect::<Vec<_>>())
}

/// `ny` is on its own way beside `new york`, and what follows is on each.
#[rstest]
#[case::one_way(&[(0, 1), (1, 1)], &[(0, 1), (1, 2)], vec![vec![0, 1]])]
#[case::same_place(&[(0, 1), (0, 1), (1, 1)], &[(0, 1), (1, 2)], vec![vec![0, 2], vec![1, 2]])]
#[case::two_ways(&[(0, 1), (1, 1), (1, 2), (2, 1), (3, 1)], &[(0, 1), (1, 3), (3, 4)], vec![vec![0, 1, 3, 4], vec![0, 2, 4]])]
#[case::three_ways(
    &[(0, 1), (0, 2), (0, 4), (1, 3), (2, 1), (3, 1)],
    &[(0, 4)],
    vec![vec![0, 3], vec![1, 4, 5], vec![2]]
)]
#[case::a_way_that_ends_nowhere(&[(0, 1), (0, 3), (1, 1)], &[(0, 3)], vec![vec![1]])]
#[case::after_a_gap(&[(0, 1), (2, 1)], &[(0, 1), (1, 3)], vec![vec![0, 1]])]
fn ways_through(
    #[case] words: &[(u32, u32)],
    #[case] sections: &[(usize, usize)],
    #[case] ways: Vec<Vec<usize>>,
) {
    let graph = graph(words);

    assert_eq!(graph.sections(), sections);
    assert_eq!(graph.ways(0, graph.end(), 100), ways);
}

#[test]
fn a_fork_is_where_words_lead_to_different_places() {
    let graph = graph(&[(0, 1), (0, 1), (1, 1), (1, 2), (2, 1)]);

    assert!(!graph.forks(0));
    assert!(graph.forks(1));
    assert!(!graph.forks(2));
    assert_eq!(graph.at(1).collect::<Vec<_>>(), [2, 3]);
}

#[test]
fn a_step_is_the_distance_to_the_word_before() {
    let graph = graph(&[(1, 1), (1, 1), (4, 1)]);

    assert_eq!([graph.step(0), graph.step(1), graph.step(2)], [2, 2, 3]);
}

/// Ten places with two words each have 1,024 ways.
#[test]
fn no_more_ways_than_asked_for() {
    let words: Vec<(u32, u32)> = (0..20).map(|word| (word / 2, 1)).collect();
    let graph = graph(&words);

    assert_eq!(graph.ways(0, graph.end(), 7).len(), 7);
    assert_eq!(graph.ways(0, graph.end(), 2_000).len(), 1_024);
}
