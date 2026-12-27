use rstest::rstest;

use super::of;
use crate::judgments::Ratings;

fn ratings(rated: &[(&str, f64)], zeros: usize) -> Ratings {
    let rated = rated.iter().map(|(id, rating)| ((*id).to_owned(), *rating));
    rated
        .chain((0..zeros).map(|at| (format!("zero {at}"), 0.0)))
        .collect()
}

/// Coverage, precision, recall, average precision, reciprocal rank, DCG and NDCG, worked out by hand.
#[rstest]
#[case::best_first(
    &["a", "b", "c", "d"], ratings(&[("a", 1.0), ("b", 0.0), ("c", 0.5), ("x", 1.0)], 0), 3,
    [0.75, 0.33, 0.5, 0.5, 1.0, 1.21, 0.66]
)]
#[case::best_last(
    &["one", "two", "four"], ratings(&[("one", 1.0), ("two", 2.0), ("four", 4.0)], 17), 3,
    [1.0, 0.67, 1.0, 0.58, 0.5, 10.39, 0.6]
)]
#[case::more_relevant_ones_than_a_tenth(
    &["one", "two"], ratings(&[("one", 6.0), ("two", 9.0), ("three", 10.0)], 0), 10,
    [1.0, 0.0, 0.0, 0.0, 0.0, 385.41, 0.28]
)]
#[case::nothing_found(&[], ratings(&[("a", 1.0)], 0), 3, [0.0; 7])]
#[case::nothing_judged(&["a"], ratings(&[], 0), 3, [0.0; 7])]
#[case::nothing_relevant(&["zero 0"], ratings(&[], 2), 1, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])]
fn metrics_of_hits(
    #[case] hits: &[&str],
    #[case] ratings: Ratings,
    #[case] size: usize,
    #[case] expected: [f64; 7],
) {
    let hits: Vec<String> = hits.iter().map(|id| (*id).to_owned()).collect();
    let metrics = of(&hits, &ratings, size);
    let names: Vec<_> = metrics
        .iter()
        .filter_map(|metric| metric["metric"].as_str())
        .collect();
    let at = |name: &str| format!("{name}@{size}");
    let [coverage, precision, recall, map, dcg, ndcg] =
        ["Coverage", "Precision", "Recall", "MAP", "DCG", "NDCG"].map(at);
    assert_eq!(
        names,
        [&*coverage, &precision, &recall, &map, "MRR", &dcg, &ndcg]
    );
    let values: Vec<_> = metrics
        .iter()
        .filter_map(|metric| metric["value"].as_f64())
        .collect();
    assert_eq!(values, expected);
}
