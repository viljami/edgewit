use rstest::rstest;
use serde_json::json;

use crate::settings::IndexSettings;

#[test]
fn a_catalog_from_before_the_limits_reads_and_writes_as_it_was() {
    let stored = json!({"number_of_shards": 1, "number_of_replicas": 0, "max_terms_count": 70_000});

    let settings: IndexSettings = serde_json::from_value(stored.clone()).unwrap();

    assert_eq!(settings.limits.max_terms(), 70_000);
    assert_eq!(settings.limits.total_fields(), 1000);
    assert_eq!(settings.limits.max_regex(), 1000);
    assert_eq!(serde_json::to_value(&settings).unwrap(), stored);
}

#[test]
fn a_limit_that_was_set_is_kept() {
    let settings =
        IndexSettings::parse(&json!({"mapping": {"depth": {"limit": 30}}, "max_regex_length": 5}))
            .unwrap();

    let stored = serde_json::to_value(&settings).unwrap();
    let read: IndexSettings = serde_json::from_value(stored).unwrap();

    assert_eq!(read, settings);
    assert_eq!(read.limits.depth(), 30);
    assert_eq!(read.limits.max_regex(), 5);
}

/// `GET` shows the limits that the index was given, and an analyzer may be as wide as its own limit says.
#[test]
fn limits_of_analyzers_are_shown_and_used() {
    let parsed = IndexSettings::parse(&json!({"max_ngram_diff": 2, "max_shingle_diff": "4"}));

    let limits = parsed.unwrap().limits;

    let mut shown = json!({});
    limits.render(&mut shown);
    assert_eq!(
        shown,
        json!({"max_ngram_diff": "2", "max_shingle_diff": "4"})
    );
    let differences = limits.differences();
    assert_eq!(
        (differences.ngrams, differences.shingles),
        (Some(2), Some(4))
    );
}

/// OpenSearch reads these as 32-bit numbers.
#[rstest]
#[case("max_ngram_diff")]
#[case("max_shingle_diff")]
fn a_limit_of_analyzers_is_an_int(#[case] name: &str) {
    let refused = IndexSettings::parse(&json!({name: 3_000_000_000_i64})).unwrap_err();

    assert_eq!(
        refused.reason,
        format!("Failed to parse value [3000000000] for setting [index.{name}]")
    );
}
