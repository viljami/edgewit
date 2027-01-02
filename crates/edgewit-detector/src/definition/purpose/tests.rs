//! Forecasters, with what OpenSearch 3.10.1 answered for the same bodies.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::definition::Definition;

/// A forecaster of the sum of `v` each minute, with the `fields` of `more` in place of its own.
fn read(more: Value) -> Result<Definition, Refusal> {
    let mut body = json!({
        "name": "f1", "description": "d", "time_field": "ts", "indices": ["sales"],
        "feature_attributes": [feature("total")],
        "forecast_interval": minutes(1), "window_delay": minutes(1),
    });
    let Value::Object(more) = more else {
        panic!("the fields are an object");
    };
    for (name, value) in more {
        body[name] = value;
    }
    Definition::of(Purpose::Forecast, &body)
}

fn feature(name: &str) -> Value {
    json!({
        "feature_id": "i", "feature_name": name, "feature_enabled": true,
        "aggregation_query": {(name): {"sum": {"field": "v"}}}
    })
}

fn minutes(interval: i64) -> Value {
    json!({"period": {"interval": interval, "unit": "Minutes"}})
}

#[test]
fn a_forecaster_shows_what_was_left_out() {
    let forecaster = read(json!({})).expect("a forecaster");
    let expected = json!({
        "name": "f1", "description": "d", "time_field": "ts", "indices": ["sales"],
        "feature_attributes": [feature("total")],
        "forecast_interval": minutes(1), "window_delay": minutes(1),
        "filter_query": {"match_all": {"boost": 1.0}},
        "history": 40, "horizon": 24, "shingle_size": 8, "recency_emphasis": 2560,
        "schema_version": 0, "last_update_time": 7
    });
    let shown = forecaster.render(7);
    assert_eq!(shown, expected);
    assert_eq!(Definition::of(Purpose::Forecast, &shown), Ok(forecaster));
}

#[rstest]
#[case::as_they_are(json!({}), (8, 24, 40))]
#[case::the_farthest(json!({"horizon": 384}), (128, 384, 160))]
#[case::a_far_horizon(json!({"horizon": 60}), (20, 60, 52))]
#[case::a_near_horizon(json!({"horizon": "12"}), (8, 12, 40))]
#[case::few_shingles(json!({"shingle_size": 4}), (4, 12, 36))]
#[case::many_shingles(json!({"shingle_size": 128}), (128, 384, 160))]
#[case::a_season(json!({"suggested_seasonality": 48}), (24, 72, 56))]
#[case::a_season_and_a_horizon(json!({"suggested_seasonality": 20, "horizon": 90}), (30, 90, 62))]
#[case::a_history(json!({"history": 50}), (8, 24, 50))]
fn rows_together_ahead_and_to_learn_from(
    #[case] more: Value,
    #[case] expected: (usize, usize, usize),
) {
    let forecaster = read(more).expect("a forecaster");
    assert_eq!(
        (forecaster.shingles, forecaster.horizon, forecaster.history),
        expected
    );
}

#[rstest]
#[case::a_name_with_a_space(json!({"name": "a b"}), 500, "name", "Valid characters for name are a-z, A-Z, 0-9, -(hyphen), _(underscore) and .(period)")]
#[case::a_long_name(json!({"name": "x".repeat(65)}), 500, "name", "Name should be shortened. The maximum limit is 64 characters.")]
#[case::no_interval(json!({"forecast_interval": minutes(0)}), 400, "forecast_interval", "Forecast interval must be a positive integer")]
#[case::a_negative_interval(json!({"forecast_interval": minutes(-1)}), 400, "forecast_interval", "Forecasting interval must be a positive integer")]
#[case::no_horizon(json!({"horizon": 0}), 400, "horizon", "Horizon size must be a positive integer no larger than 384. Got 0")]
#[case::beyond_the_horizon(json!({"horizon": 385}), 400, "horizon", "Horizon size must be a positive integer no larger than 384. Got 385")]
#[case::few_shingles(json!({"shingle_size": 3}), 400, "shingle_size", "Suggested shingle size must be between 4 and 128. Got 3.")]
#[case::a_short_season(json!({"suggested_seasonality": 7}), 400, "suggested_seasonality", "Suggested seasonality must be between 8 and 256. Got 7.")]
#[case::two_features(json!({"feature_attributes": [feature("a"), feature("b")]}), 400, "feature_attributes", "Can't create more than 1 feature(s)")]
#[case::an_index_of_detectors(json!({"result_index": "opensearch-ad-plugin-result-a"}), 400, "result_index", "Result index must start with opensearch-forecast-result-")]
#[case::an_odd_frequency(json!({"frequency": {"period": {"interval": 90, "unit": "Seconds"}}}), 400, "frequency", "Frequency (90 seconds) must be a multiple of interval (1 minutes), including the interval itself.")]
#[case::ppl(json!({"source_type": "ppl"}), 400, "general_settings", "Edgewit does not support forecasters with the source_type PPL")]
fn a_forecaster_that_cannot_be_is_refused(
    #[case] more: Value,
    #[case] status: u16,
    #[case] part: &str,
    #[case] reason: &str,
) {
    let refusal = read(more).expect_err("a refusal");
    assert_eq!(
        (refusal.status, refusal.issue, refusal.reason.as_str()),
        (status, Some(part), reason)
    );
}

#[test]
fn an_index_of_its_own_says_that_it_is_not_flat() {
    let shown = read(json!({"result_index": "opensearch-forecast-result-a", "rules": [1]}));
    let shown = shown.expect("a forecaster").render(1);
    assert_eq!(shown["flatten_custom_result_index"], false);
    assert_eq!(shown["result_index"], "opensearch-forecast-result-a");
    assert_eq!(
        (shown.get("rules"), shown.get("detector_type")),
        (None, None)
    );
}

#[test]
fn a_name_is_taken_once_and_there_are_not_too_many() {
    let taken = Purpose::Forecast.taken("a");
    let reason =
        "Cannot create forecasters with name [a] as it's already used by another forecaster";
    assert_eq!((taken.status, taken.issue), (409, Some("name")));
    assert_eq!(taken.reason, reason);
    let many = Purpose::Forecast.too_many(10, true);
    assert_eq!((many.status, many.issue), (400, Some("general_settings")));
    assert_eq!(many.reason, "Can't create more than 10 HC forecasters.");
}
