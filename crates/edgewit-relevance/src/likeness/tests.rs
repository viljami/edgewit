use rstest::rstest;

use super::of;

/// The first case is an answer of OpenSearch's, the others are worked out by hand.
#[rstest]
#[case::another_order(&["3", "4", "1", "2"], &["1", "2", "3", "4"], [1.0, 0.16, 0.37, 1.0])]
#[case::same(&["1", "2"], &["1", "2"], [1.0; 4])]
#[case::one_of_three(&["a", "b", "c"], &["b"], [0.33, 0.19, 0.27, 0.67])]
#[case::nothing_shared(&["a"], &["b"], [0.0; 4])]
#[case::nothing_found(&["a"], &[], [0.0; 4])]
#[case::nothing_at_all(&[], &[], [0.0; 4])]
fn likeness_of_hits(#[case] one: &[&str], #[case] other: &[&str], #[case] expected: [f64; 4]) {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let found = of(&ids(one), &ids(other));
    let names: Vec<_> = found
        .iter()
        .filter_map(|one| one["metric"].as_str())
        .collect();
    assert_eq!(names, ["jaccard", "rbo50", "rbo90", "frequencyWeighted"]);
    let values: Vec<_> = found
        .iter()
        .filter_map(|one| one["value"].as_f64())
        .collect();
    assert_eq!(values, expected);
}
