//! Histograms over numbers above 2^53, where a `double` has no longer every whole number (ADR 0368). The answers are
//! OpenSearch 3.10.1's.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// Twenty numbers from 2^53 + 1 on.
#[fixture]
fn numbers() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"n": {"type": "long"}}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for more in 1..=20_i64 {
        items.put(&more.to_string(), &json!({"n": (1_i64 << 53) + more}));
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The last three digits of each key, and how many documents it has.
fn steps(answer: &Value) -> Vec<(u64, u64)> {
    let buckets = answer["buckets"].as_array().unwrap();
    let step = |bucket: &Value| {
        let key = format!("{:.0}", bucket["key"].as_f64().unwrap());
        let last = key.strip_prefix("9007199254").unwrap().parse().unwrap();
        (last, bucket["doc_count"].as_u64().unwrap())
    };
    buckets.iter().map(step).collect()
}

#[rstest]
#[case::by_three(json!({"interval": 3}), &[
    (740_990, 1), (740_992, 1), (740_996, 4), (741_000, 3), (741_002, 4), (741_004, 1), (741_008, 4), (741_012, 2),
])]
#[case::to_a_bound(json!({"interval": 5, "extended_bounds": {"min": 9_007_199_254_740_990_i64, "max": 9_007_199_254_741_020_i64}}), &[
    (740_990, 2), (740_996, 4), (741_000, 7), (741_004, 4), (741_010, 3), (741_016, 0), (741_020, 0),
])]
#[case::without_empty_ones(json!({"interval": 1, "min_doc_count": 1}), &[
    (740_992, 1), (740_994, 1), (740_996, 3), (740_998, 1), (741_000, 3), (741_002, 1), (741_004, 3), (741_006, 1),
    (741_008, 3), (741_010, 1), (741_012, 2),
])]
fn a_step_goes_on_from_the_last_key(
    numbers: Items,
    #[case] mut histogram: Value,
    #[case] expected: &[(u64, u64)],
) {
    histogram["field"] = json!("n");
    let request = json!({"size": 0, "aggs": {"a": {"histogram": histogram}}});
    let found = numbers.search(&request).unwrap().aggregations.unwrap();
    assert_eq!(steps(&found["a"]), expected);
}

#[rstest]
fn a_step_lost_in_the_precision_is_refused(numbers: Items) {
    let histogram = json!({"histogram": {"field": "n", "interval": 1}});
    let request = json!({"size": 0, "aggs": {"a": histogram}});
    let error = numbers.search(&request).unwrap_err();
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(
        cause.reason,
        "Failed to advance histogram bucket key [9.007199254740992E15] with interval [1.0]"
    );
}
