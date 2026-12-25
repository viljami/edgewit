//! Scores that OpenSearch 3.10.1 gave for hits rated 3, 0, not at all, 2 and not at all, of documents rated 3, 0, 2 and 1.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Kind, Metric};

const HITS: [Option<i32>; 5] = [Some(3), Some(0), None, Some(2), None];
const RATED: [i32; 4] = [3, 0, 2, 1];

const fn precision(threshold: i32, ignore_unlabeled: bool) -> Kind {
    Kind::Precision {
        threshold,
        ignore_unlabeled,
    }
}

const fn dcg(normalize: bool, unknown: Option<i32>) -> Kind {
    Kind::Dcg { normalize, unknown }
}

const fn expected(maximum: i32, unknown: Option<i32>) -> Kind {
    Kind::ExpectedReciprocalRank { maximum, unknown }
}

#[rstest]
#[case::precision(precision(1, false), 5, 0.4, json!({"precision": {"relevant_docs_retrieved": 2, "docs_retrieved": 5}}))]
#[case::precision_of_rated(precision(2, true), 5, 2.0 / 3.0, json!({"precision": {"relevant_docs_retrieved": 2, "docs_retrieved": 3}}))]
#[case::precision_of_two(precision(2, true), 2, 0.5, json!({"precision": {"relevant_docs_retrieved": 1, "docs_retrieved": 2}}))]
#[case::precision_of_none(precision(1, false), 0, 0.0, json!({"precision": {"relevant_docs_retrieved": 0, "docs_retrieved": 0}}))]
#[case::recall(Kind::Recall { threshold: 1 }, 5, 0.666_666_666_666_666_6, json!({"recall": {"relevant_docs_retrieved": 2, "relevant_docs": 3}}))]
#[case::recall_of_two(Kind::Recall { threshold: 2 }, 2, 0.5, json!({"recall": {"relevant_docs_retrieved": 1, "relevant_docs": 2}}))]
#[case::nothing_relevant(Kind::Recall { threshold: 9 }, 5, 0.0, json!({"recall": {"relevant_docs_retrieved": 0, "relevant_docs": 0}}))]
#[case::first(Kind::ReciprocalRank { threshold: 1 }, 5, 1.0, json!({"mean_reciprocal_rank": {"first_relevant": 1}}))]
#[case::no_first(Kind::ReciprocalRank { threshold: 8 }, 5, 0.0, json!({"mean_reciprocal_rank": {"first_relevant": -1}}))]
#[case::dcg(dcg(false, None), 5, 8.292_029_674_220_18, json!({"dcg": {"dcg": 8.292_029_674_220_18, "unrated_docs": 2}}))]
#[case::normalized(dcg(true, None), 5, 0.882_808_018_370_203_2, json!({"dcg": {
    "dcg": 8.292_029_674_220_18, "ideal_dcg": 9.392_789_260_714_371, "normalized_dcg": 0.882_808_018_370_203_2, "unrated_docs": 2,
}}))]
#[case::normalized_of_two(dcg(true, Some(1)), 2, 0.787_154_602_990_972, json!({"dcg": {
    "dcg": 7.0, "ideal_dcg": 8.892_789_260_714_371, "normalized_dcg": 0.787_154_602_990_972, "unrated_docs": 0,
}}))]
#[case::normalized_of_none(dcg(true, None), 0, 0.0, json!({"dcg": {"dcg": 0.0, "unrated_docs": 0}}))]
#[case::expected(expected(3, None), 5, 0.886_718_75, json!({"expected_reciprocal_rank": {"unrated_docs": 2}}))]
#[case::expected_of_two(expected(3, Some(1)), 2, 0.875, json!({"expected_reciprocal_rank": {"unrated_docs": 0}}))]
fn scores_are_those_of_opensearch(
    #[case] kind: Kind,
    #[case] hits: usize,
    #[case] score: f64,
    #[case] details: Value,
) {
    let metric = Metric { kind, k: 10 };
    let (found, shown) = metric.score(&HITS[..hits], &RATED);
    assert!((found - score).abs() < 1e-15, "{found}");
    assert_eq!(shown, details);
}

/// Worked out by hand: hits without a rating count as rated 1.
#[test]
fn an_unknown_document_has_the_rating_given_for_it() {
    let hits = [None, Some(1)];
    let score = |kind| Metric { kind, k: 10 }.score(&hits, &[1]).0;
    assert!((score(dcg(false, Some(1))) - (1.0 + 1.0 / 3_f64.log2())).abs() < 1e-15);
    // Each stops half of those who read on: 1/2, and 1/2 · 1/2 at rank 2.
    assert!((score(expected(1, Some(1))) - 0.625).abs() < 1e-15);
}

#[test]
fn a_later_first_hit_gives_one_over_its_rank() {
    let metric = Metric {
        kind: Kind::ReciprocalRank { threshold: 2 },
        k: 10,
    };
    let (score, details) = metric.score(&[None, Some(1), Some(2), Some(3)], &[]);
    assert!((score - 1.0 / 3.0).abs() < 1e-15);
    assert_eq!(
        details,
        json!({"mean_reciprocal_rank": {"first_relevant": 3}})
    );
}
