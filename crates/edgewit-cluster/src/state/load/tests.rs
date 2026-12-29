use rstest::rstest;

use super::{By, Load};

/// Nodes `a` and `b` with these copies: of index `u1`, and of others.
fn load(by_index: bool, a: (usize, usize), b: (usize, usize)) -> Load {
    let mut load = Load {
        nodes: ["a", "b"].map(|node| (node.to_owned(), 0)).into(),
        by: if by_index { By::Index } else { By::Count },
        ..Load::default()
    };
    for (node, (own, others)) in [("a", a), ("b", b)] {
        (0..own).for_each(|_| load.add("u1", node));
        (0..others).for_each(|_| load.add("u2", node));
    }
    load
}

#[rstest]
#[case::two_of_the_index_to_none(true, (2, 0), (0, 0), true)]
#[case::one_of_the_index_to_none(true, (1, 0), (0, 0), false)]
#[case::three_of_others_to_none(true, (0, 3), (0, 0), true)]
#[case::two_of_others_to_none(true, (0, 2), (0, 0), false)]
#[case::to_the_heavier(true, (0, 0), (2, 0), false)]
#[case::by_count_two_more(false, (2, 1), (1, 0), true)]
#[case::by_count_one_more(false, (2, 0), (1, 0), false)]
fn a_move_improves_when_the_node_is_more_than_the_threshold_heavier(
    #[case] by_index: bool,
    #[case] a: (usize, usize),
    #[case] b: (usize, usize),
    #[case] expected: bool,
) {
    assert_eq!(load(by_index, a, b).improves("u1", "a", "b"), expected);
}

/// `balance.shard` 0.45 and `balance.index` 0.55, in millionths of millionths.
#[test]
fn a_copy_of_the_index_weighs_more_than_one_of_another() {
    let (a, b) = ("a".to_owned(), "b".to_owned());
    let weighed = load(true, (0, 3), (1, 0));
    assert_eq!(
        weighed.lightest("u1"),
        [(1_000_000_000_000, &b), (1_350_000_000_000, &a)]
    );
    assert_eq!(
        weighed.lightest("u2"),
        [(450_000_000_000, &b), (3_000_000_000_000, &a)]
    );
    let counted = load(false, (0, 3), (1, 0));
    assert_eq!(counted.lightest("u1"), [(1, &b), (3, &a)]);
}
