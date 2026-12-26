use edgewit_forest::Fill;
use rstest::rstest;
use serde_json::json;

use super::*;

/// A detector of the average of `v` each minute, with the `fields` of `more` in place of its own.
fn body(more: Value) -> Value {
    let mut body = json!({
        "name": "d1", "time_field": "t", "indices": ["ts"],
        "feature_attributes": [
            {"feature_id": "i", "feature_name": "f1", "aggregation_query": {"a": {"avg": {"field": "v"}}}}
        ],
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    let Value::Object(more) = more else {
        panic!("the fields are an object");
    };
    for (name, value) in more {
        body[name] = value;
    }
    body
}

fn detector(more: Value) -> Definition {
    Definition::parse(&body(more)).expect("a detector")
}

#[test]
fn a_detector_shows_what_was_left_out() {
    let shown = detector(json!({})).render(7);
    let condition = |kind: &str| json!({"feature_name": "f1", "threshold_type": kind, "operator": "LTE", "value": 0.2});
    let expected = json!({
        "name": "d1",
        "description": "",
        "filter_query": {"match_all": {"boost": 1.0}},
        "window_delay": {"period": {"interval": 0, "unit": "Seconds"}},
        "shingle_size": 8,
        "schema_version": 0,
        "feature_attributes": [{
            "feature_id": "i", "feature_name": "f1", "feature_enabled": true,
            "aggregation_query": {"a": {"avg": {"field": "v"}}}
        }],
        "recency_emphasis": 2560,
        "history": 40,
        "time_field": "t",
        "indices": ["ts"],
        "last_update_time": 7,
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}},
        "detector_type": "SINGLE_ENTITY",
        "rules": [{"action": "IGNORE_ANOMALY", "conditions": [
            condition("ACTUAL_OVER_EXPECTED_RATIO"), condition("EXPECTED_OVER_ACTUAL_RATIO")
        ]}]
    });
    assert_eq!(shown, expected);
}

#[test]
fn a_detector_that_is_shown_can_be_read_again() {
    let all = detector(json!({
        "description": "all of it", "filter_query": {"term": {"a": 1}}, "shingle_size": 4, "history": 50,
        "recency_emphasis": 100, "category_field": ["host"], "window_delay": {"period": {"interval": 2, "unit": "MINUTES"}},
        "imputation_option": {"method": "fixed_values", "default_fill": [{"feature_name": "f1", "data": 3}]},
        "rules": [{"action": "ignore_anomaly", "conditions": [
            {"feature_name": "f1", "threshold_type": "ACTUAL_IS_OVER_EXPECTED"}
        ]}],
        "result_index": "opensearch-ad-plugin-result-x", "result_index_ttl": 5, "ui_metadata": {"a": 1},
        "frequency": {"period": {"interval": 3, "unit": "Minutes"}}
    }));
    let shown = all.render(1);
    assert_eq!(Definition::parse(&shown), Ok(all.clone()));
    assert_eq!(shown["detector_type"], "MULTI_ENTITY");
    assert_eq!(shown["category_field"], json!(["host"]));
    assert_eq!(shown["result_index"], "opensearch-ad-plugin-result-x");
    assert_eq!(shown["ui_metadata"], json!({"a": 1}));
    assert_eq!(
        shown["window_delay"],
        json!({"period": {"interval": 2, "unit": "Minutes"}})
    );
    assert_eq!(
        (
            all.days("result_index_ttl"),
            all.days("result_index_min_age")
        ),
        (Some(5), None)
    );
    assert_eq!((all.every(), all.interval.millis()), (180_000, 60_000));
}

#[test]
fn what_is_about_an_index_of_results_needs_one() {
    let shown = detector(json!({"result_index_ttl": 5, "ui_metadata": 1})).render(1);
    assert_eq!(
        (shown.get("result_index_ttl"), &shown["ui_metadata"]),
        (None, &json!(1))
    );
}

#[rstest]
#[case::no_name(json!({"name": ""}), "name", "name should be set")]
#[case::a_name_with_a_space(json!({"name": "a b"}), "name", "Valid characters for name are a-z, A-Z, 0-9, -(hyphen), _(underscore) and .(period)")]
#[case::a_long_name(json!({"name": "x".repeat(65)}), "name", "Name should be shortened. The maximum limit is 64 characters.")]
#[case::no_time(json!({"time_field": null}), "time_field", "Time field should be set")]
#[case::no_indices(json!({"indices": []}), "indices", "Indices should be set")]
#[case::ppl(json!({"source_type": "ppl"}), "general_settings", "Edgewit does not support detectors with the source_type PPL")]
#[case::a_feature_of_nothing(json!({"feature_attributes": [{"feature_name": "f1"}]}), "feature_attributes", "feature_attributes.aggregation_query must be set when source_type is OPENSEARCH.")]
#[case::another_index(json!({"result_index": "foo"}), "result_index", "Result index must start with opensearch-ad-plugin-result-")]
#[case::capitals_in_an_index(json!({"result_index": "opensearch-ad-plugin-result-A"}), "result_index", "Result index name has invalid character. Valid characters are a-z, 0-9, -(hyphen) and _(underscore)")]
#[case::a_long_index(json!({"result_index": format!("opensearch-ad-plugin-result-{}", "x".repeat(228))}), "result_index", "Result index name size must contains less than 255 characters")]
#[case::flat_results(json!({"result_index": "opensearch-ad-plugin-result-a", "flatten_custom_result_index": true}), "result_index", "Edgewit does not support flatten_custom_result_index")]
#[case::no_recency(json!({"recency_emphasis": 1}), "recency_emphasis", "Recency emphasis must be an integer greater than 1.")]
#[case::a_long_description(json!({"description": "x".repeat(1001)}), "description", "Description length is too long. Max length is 1000 characters.")]
#[case::no_interval(json!({"detection_interval": {"period": {"interval": 0, "unit": "Minutes"}}}), "detection_interval", "Detection interval must be a positive integer")]
#[case::a_negative_interval(json!({"detection_interval": {"period": {"interval": -1, "unit": "Minutes"}}}), "detection_interval", "Detection interval must be a positive integer")]
#[case::a_negative_delay(json!({"window_delay": {"period": {"interval": -1, "unit": "Minutes"}}}), "window_delay", "Window delay interval must be a positive integer")]
#[case::three_categories(json!({"category_field": ["a", "b", "c"]}), "category_field", "Currently we only support up to 2 categorical field/s in order to bound system resource consumption.")]
#[case::no_shingles(json!({"shingle_size": 0}), "shingle_size", "Suggested shingle size must be between 1 and 128. Got 0.")]
#[case::too_many_shingles(json!({"shingle_size": 129}), "shingle_size", "Suggested shingle size must be between 1 and 128. Got 129.")]
#[case::a_long_season(json!({"suggested_seasonality": 257}), "suggested_seasonality", "Suggested seasonality must be between 2 and 256. Got 257.")]
#[case::no_history(json!({"history": 0}), "history", "We cannot look back more than 10000 intervals.")]
#[case::a_long_history(json!({"history": 10001}), "history", "We cannot look back more than 10000 intervals.")]
#[case::no_frequency(json!({"frequency": {"period": {"interval": 0, "unit": "Minutes"}}}), "frequency", "Frequency must be greater than 0.")]
#[case::an_odd_frequency(json!({"frequency": {"period": {"interval": 90, "unit": "Seconds"}}}), "frequency", "Frequency ({interval=90, unit=Seconds}) must be a multiple of interval ({interval=1, unit=Minutes}), including the interval itself.")]
#[case::a_rare_frequency(json!({"frequency": {"period": {"interval": 10001, "unit": "Minutes"}}}), "frequency", "Frequency multiple (10001) exceeds the maximum allowed value (10000). Frequency: {interval=10001, unit=Minutes}, Interval: {interval=1, unit=Minutes}.")]
#[case::the_same_feature_twice(json!({"feature_attributes": [{"feature_name": "a", "aggregation_query": {"a": {}}}, {"feature_name": "b", "aggregation_query": {"a": {}}}, {"feature_name": "a", "aggregation_query": {"a": {}}}, {"feature_name": "a", "aggregation_query": {"a": {}}}]}), "feature_attributes", "[a] appears more than once. Feature name has to be unique")]
#[case::a_feature_of_two(json!({"feature_attributes": [{"feature_name": "a", "aggregation_query": {"a": {}, "b": {}}}]}), "feature_attributes", "Custom query error: the feature [a] must have one aggregation")]
fn a_detector_that_cannot_be_is_refused_with_the_part_that_is_wrong(
    #[case] more: Value,
    #[case] part: &str,
    #[case] reason: &str,
) {
    let refusal = Definition::parse(&body(more)).expect_err("a refusal");
    assert_eq!(
        (refusal.issue, refusal.reason.as_str()),
        (Some(part), reason)
    );
    assert_eq!((refusal.status, refusal.kind), (400, "status_exception"));
}

#[rstest]
#[case::a_name(json!({"name": "x".repeat(64)}))]
#[case::a_name_that_is_a_number(json!({"name": 7}))]
#[case::a_description(json!({"description": "x".repeat(1000)}))]
#[case::an_index(json!({"result_index": format!("opensearch-ad-plugin-result-{}", "x".repeat(227))}))]
#[case::a_frequency(json!({"frequency": {"period": {"interval": 10_000, "unit": "Minutes"}}}))]
fn the_longest_that_is_allowed_is_taken(#[case] more: Value) {
    assert!(Definition::parse(&body(more)).is_ok());
}

#[test]
fn six_features_are_too_many_and_five_are_not() {
    let features = |count: usize| {
        let feature =
            |at: usize| json!({"feature_name": format!("f{at}"), "aggregation_query": {"a": {}}});
        json!({"feature_attributes": (0..count).map(feature).collect::<Vec<_>>()})
    };
    let refusal = Definition::parse(&body(features(6))).expect_err("a refusal");
    assert_eq!(refusal.reason, "Can't create more than 5 feature(s)");
    assert_eq!(detector(features(5)).features.len(), 5);
}

#[rstest]
#[case::another_unit(json!({"detection_interval": {"period": {"interval": 1, "unit": "Days"}}}), "Time unit Days is not supported")]
#[case::no_unit(json!({"detection_interval": {"period": {"interval": 1}}}), "Time unit null is not supported")]
#[case::a_schedule(json!({"detection_interval": {"cron": 1}}), "Find no schedule definition")]
#[case::a_nameless_feature(json!({"feature_attributes": [{"aggregation_query": {}}]}), "Feature name should be set")]
#[case::a_text_for_a_number(json!({"history": "x"}), "[history] must be a whole number, not [\"x\"]")]
#[case::a_text_for_a_list(json!({"rules": 1}), "[rules] must be a list, not [1]")]
#[case::a_number_in_a_list_of_texts(json!({"indices": [1]}), "[indices] must be a list of texts, not [[1]]")]
#[case::a_text_for_a_flag(json!({"feature_attributes": [{"feature_name": "a", "feature_enabled": "x"}]}), "[feature_enabled] must be true or false, not [\"x\"]")]
#[case::a_list_for_a_text(json!({"name": []}), "[name] must be text, not [[]]")]
#[case::an_interval_that_is_none(json!({"detection_interval": 3}), "[detection_interval] must be an object")]
fn a_body_that_cannot_be_read_is_refused(#[case] more: Value, #[case] reason: &str) {
    let refusal = Definition::parse(&body(more)).expect_err("a refusal");
    assert_eq!((refusal.issue, refusal.reason.as_str()), (None, reason));
    assert_eq!(
        (refusal.status, refusal.kind),
        (400, "illegal_argument_exception")
    );
}

#[rstest]
#[case::the_most(json!({"shingle_size": 128, "history": 10000, "recency_emphasis": 2, "category_field": ["a", "b"]}), (128, 10_000))]
#[case::the_least(json!({"shingle_size": 1, "history": 1}), (1, 1))]
#[case::of_a_season(json!({"suggested_seasonality": 24}), (12, 44))]
#[case::rather_than_of_a_season(json!({"suggested_seasonality": 24, "shingle_size": 3}), (3, 35))]
#[case::numbers_as_texts(json!({"shingle_size": "5", "history": "60"}), (5, 60))]
fn rows_are_as_many_as_a_detector_says(#[case] more: Value, #[case] expected: (usize, usize)) {
    let detector = detector(more);
    assert_eq!((detector.shingles, detector.history), expected);
}

#[rstest]
#[case::nothing(json!({"match_all": {}}), json!({"match_all": {"boost": 1.0}}))]
#[case::an_empty_one(json!({}), json!({"match_all": {"boost": 1.0}}))]
#[case::a_term(json!({"term": {"a": 1}}), json!({"term": {"a": 1}}))]
fn the_filter_is_shown_as_opensearch_does(#[case] query: Value, #[case] shown: Value) {
    assert_eq!(detector(json!({"filter_query": query})).filter, shown);
}

#[test]
fn forests_get_what_the_enabled_features_need() {
    let feature = |name: &str, enabled: bool| json!({"feature_name": name, "feature_enabled": enabled, "aggregation_query": {"a": {}}});
    let detector = detector(json!({
        "feature_attributes": [feature("a", true), feature("b", false), feature("c", true)],
        "recency_emphasis": 10, "shingle_size": 2,
        "imputation_option": {"method": "FIXED_VALUES", "default_fill": [
            {"feature_name": "c", "data": 3}, {"feature_name": "a", "data": 1}
        ]}
    }));
    let settings = detector.settings(9);
    assert_eq!((settings.width, settings.rows, settings.seed), (2, 2, 9));
    assert_eq!(settings.decay.to_bits(), 0.1_f64.to_bits());
    assert_eq!(settings.fill, Fill::Values(vec![1.0, 3.0]));
    assert_eq!(settings.ignored.above_ratio, [0.2, 0.2]);
}

#[test]
fn only_features_without_an_id_get_one() {
    let feature = |name: &str| json!({"feature_name": name, "aggregation_query": {"a": {}}});
    let mut detector = detector(json!({"feature_attributes": [
        {"feature_name": "f1", "feature_id": "i", "aggregation_query": {"a": {}}}, feature("f2"), feature("f3")
    ]}));
    let mut ids = ["x", "y"].into_iter();
    detector.name_features(|| ids.next().expect("two are enough").to_owned());
    let ids: Vec<_> = detector
        .features
        .iter()
        .filter_map(|feature| feature.id.as_deref())
        .collect();
    assert_eq!(ids, ["i", "x", "y"]);
}

#[rstest]
#[case::its_name(json!({"name": "d2", "description": "x"}), false)]
#[case::its_rules(json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": []}]}), false)]
#[case::the_filter(json!({"filter_query": {"term": {"a": 1}}}), true)]
#[case::the_interval(json!({"detection_interval": {"period": {"interval": 2, "unit": "Minutes"}}}), true)]
#[case::the_categories(json!({"category_field": ["a"]}), true)]
#[case::a_feature(json!({"feature_attributes": [{"feature_name": "f1", "aggregation_query": {"a": {"max": {"field": "v"}}}}]}), true)]
fn a_change_of_what_is_watched_makes_another_stream(#[case] more: Value, #[case] is_other: bool) {
    assert_eq!(
        detector(json!({})).is_other_stream(&detector(more)),
        is_other
    );
}

#[rstest]
#[case::on("true", 1)]
#[case::off("false", 0)]
fn a_flag_may_be_a_text(#[case] flag: &str, #[case] enabled: usize) {
    let feature =
        json!({"feature_name": "a", "feature_enabled": flag, "aggregation_query": {"a": {}}});
    let detector = detector(json!({"feature_attributes": [feature]}));
    assert_eq!(detector.enabled().len(), enabled);
}
