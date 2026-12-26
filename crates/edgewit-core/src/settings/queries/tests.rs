use rstest::rstest;
use serde_json::{Value, json};

use super::{ActiveCopies, QueryRules};
use crate::{error::told::told, settings::IndexSettings};

/// The compat tests hold OpenSearch against the same list.
#[test]
fn values_are_checked_as_in_opensearch() {
    let values: Vec<[String; 3]> = serde_json::from_str(include_str!("tests/values.json")).unwrap();
    for [key, value, expected] in values {
        let read = IndexSettings::parse(&json!({key.as_str(): value, "number_of_replicas": 0}));
        // The copies are compared where an index is created or updated.
        let checked = read.and_then(|settings| settings.check_active_copies());
        assert_eq!(
            checked.as_ref().err().map(told).unwrap_or_default(),
            expected,
            "{key}: {value}"
        );
    }
}

#[rstest]
#[case::nothing_given(json!({}), (false, true, 20), 10_000, ActiveCopies::Count(1))]
#[case::everything(
    json!({
        "query_string.lenient": true, "query.parse.allow_unmapped_fields": "false", "query.max_nested_depth": 3,
        "analyze.max_token_count": "7", "write.wait_for_active_shards": "all"
    }),
    (true, false, 3),
    7,
    ActiveCopies::All
)]
#[case::so_many(json!({"write.wait_for_active_shards": "2"}), (false, true, 20), 10_000, ActiveCopies::Count(2))]
fn what_they_say(
    #[case] given: Value,
    #[case] rules: (bool, bool, usize),
    #[case] tokens: usize,
    #[case] copies: ActiveCopies,
) {
    let settings = IndexSettings::parse(&given).unwrap();

    let expected = QueryRules {
        lenient: rules.0,
        allows_unmapped: rules.1,
        nested_depth: rules.2,
    };
    assert_eq!(settings.query_rules(), expected);
    assert_eq!(settings.max_tokens(), tokens);
    assert_eq!(settings.active_copies(), copies);
}

#[rstest]
#[case::as_many("2", 1, true)]
#[case::one_more("3", 1, false)]
#[case::whatever_there_is("all", 0, true)]
#[case::the_default("1", 0, true)]
fn no_more_copies_than_there_are(#[case] waits: &str, #[case] replicas: u32, #[case] fits: bool) {
    let given = json!({"write.wait_for_active_shards": waits, "number_of_replicas": replicas});
    let settings = IndexSettings::parse(&given).unwrap();

    assert_eq!(settings.check_active_copies().is_ok(), fits);
    assert_eq!(settings.check_active_in_template(&given).is_ok(), fits);
}

#[test]
fn a_template_without_replicas_waits_for_the_primary_only() {
    let given = json!({"write.wait_for_active_shards": 2});
    let settings = IndexSettings::parse(&given).unwrap();

    let error = settings.check_active_in_template(&given).unwrap_err();

    let reason = "invalid index.write.wait_for_active_shards[2]: cannot be greater than number of shard copies [1]";
    assert_eq!(error.reason, reason);
    assert!(settings.check_active_copies().is_ok());
}
