use edgewit_forest::Said;
use rstest::rstest;

use super::*;

fn detector(more: &Value) -> Definition {
    let feature = |id: &str| json!({"feature_id": id, "feature_name": format!("n{id}"), "aggregation_query": {"a": {}}});
    let mut body = json!({
        "name": "d", "time_field": "t", "indices": ["i"],
        "feature_attributes": [feature("x"), feature("y")],
        "detection_interval": {"period": {"interval": 1, "unit": "Seconds"}}
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    Definition::parse(&body).expect("a detector")
}

fn row() -> Row {
    Row {
        start: 9000,
        end: 10_000,
        values: vec![1.0, 2.0],
    }
}

fn judged(back: usize) -> Judged {
    let anomaly = Anomaly {
        grade: 0.75,
        back,
        time: 0,
        values: vec![1.0, 7.0],
        expected: Some(vec![1.5, 3.0]),
        parts: vec![0.25, 0.75],
    };
    Judged {
        said: Said {
            score: 2.0,
            confidence: 1.25,
            threshold: 1.0,
            seen: 50,
            anomaly: Some(anomaly),
        },
        filled: None,
    }
}

fn of(detector: &Definition) -> Of<'_> {
    Of {
        detector,
        id: Some("id"),
        entity: None,
        model: Some("m"),
        task: None,
    }
}

#[test]
fn a_result_has_the_fields_of_opensearch() {
    let detector = detector(&json!({}));
    let by_feature =
        |x: f64, y: f64| json!([{"feature_id": "x", "data": x}, {"feature_id": "y", "data": y}]);
    let expected = json!({
        "detector_id": "id",
        "schema_version": 7,
        "data_start_time": 9000,
        "data_end_time": 10_000,
        "execution_start_time": 5,
        "execution_end_time": 5,
        "model_id": "m",
        "feature_data": [
            {"feature_id": "x", "feature_name": "nx", "data": 1.0}, {"feature_id": "y", "feature_name": "ny", "data": 2.0}
        ],
        "anomaly_score": 2.0,
        "anomaly_grade": 0.75,
        "confidence": 1.0,
        "threshold": 1.0,
        "relevant_attribution": by_feature(0.25, 0.75),
        "expected_values": [{"likelihood": 1.0, "value_list": by_feature(1.5, 3.0)}]
    });
    assert_eq!(of(&detector).result(&row(), &judged(0), 5), expected);
}

#[test]
fn an_anomaly_that_began_earlier_says_when_and_with_what() {
    let detector = detector(&json!({}));
    let result = of(&detector).result(&row(), &judged(2), 5);
    assert_eq!(result["approx_anomaly_start_time"], 7000);
    assert_eq!(
        result["past_values"],
        json!([{"feature_id": "x", "data": 1.0}, {"feature_id": "y", "data": 7.0}])
    );
}

#[test]
fn a_usual_row_has_a_grade_of_zero_and_says_whose_it_is() {
    let detector = detector(&json!({}));
    let mut usual = judged(0);
    usual.said.anomaly = None;
    let entity = Entity(vec![("host".into(), "a".into())]);
    let of = Of {
        entity: Some(&entity),
        model: None,
        task: Some("task"),
        ..of(&detector)
    };
    let result = of.result(&row(), &usual, 5);
    assert_eq!(result["anomaly_grade"], 0.0);
    assert_eq!(
        (&result["entity"], &result["task_id"]),
        (&entity.render(), &json!("task"))
    );
    assert_eq!(
        (result.get("model_id"), result.get("relevant_attribution")),
        (None, None)
    );
}

#[test]
fn filled_values_are_rounded_and_marked() {
    let detector = detector(&json!({"imputation_option": {"method": "PREVIOUS"}}));
    let filled = Judged {
        filled: Some((vec![1.23456, 2.0], vec![false, true])),
        ..judged(0)
    };
    let result = of(&detector).result(&row(), &filled, 5);
    assert_eq!(result["feature_data"][0]["data"], 1.235);
    let marked =
        json!([{"feature_id": "x", "imputed": false}, {"feature_id": "y", "imputed": true}]);
    assert_eq!(result["feature_imputed"], marked);
}

#[rstest]
// `y` had most to do with it, and is above what was expected.
#[case::on_the_side_that_nobody_minds("ny", "ACTUAL_IS_OVER_EXPECTED", 0.0)]
#[case::on_the_other_side("ny", "ACTUAL_IS_BELOW_EXPECTED", 0.75)]
#[case::of_a_feature_with_less_to_do_with_it("nx", "ACTUAL_IS_BELOW_EXPECTED", 0.75)]
fn a_rule_ignores_a_side(#[case] feature: &str, #[case] kind: &str, #[case] grade: f64) {
    let condition = json!({"feature_name": feature, "threshold_type": kind});
    let detector =
        detector(&json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": [condition]}]}));
    assert_eq!(
        of(&detector).result(&row(), &judged(0), 5)["anomaly_grade"],
        grade
    );
}

#[test]
fn values_as_expected_are_on_no_side() {
    let conditions = json!([
        {"feature_name": "ny", "threshold_type": "ACTUAL_IS_BELOW_EXPECTED"},
        {"feature_name": "ny", "threshold_type": "ACTUAL_IS_OVER_EXPECTED"}
    ]);
    let detector =
        detector(&json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": conditions}]}));
    let mut same = judged(0);
    if let Some(anomaly) = &mut same.said.anomaly {
        anomaly.expected = Some(anomaly.values.clone());
    }
    assert_eq!(
        of(&detector).result(&row(), &same, 5)["anomaly_grade"],
        0.75
    );
}

#[test]
fn an_error_has_no_score() {
    let detector = detector(&json!({}));
    let result = of(&detector).error(&row(), NO_DATA, 5);
    assert_eq!(
        (&result["error"], result.get("anomaly_score")),
        (&json!(NO_DATA), None)
    );
    assert_eq!(result["data_end_time"], 10_000);
}

#[test]
fn a_preview_shows_no_execution_and_no_confidence_before_there_is_a_score() {
    let detector = detector(&json!({}));
    let shown = of(&detector).preview(&row(), &judged(0));
    assert_eq!(
        (
            shown.get("execution_start_time"),
            shown.get("execution_end_time")
        ),
        (None, None)
    );
    assert_eq!(
        (&shown["schema_version"], &shown["confidence"]),
        (&json!(0), &json!(1.0))
    );
    let mut early = judged(0);
    early.said.score = 0.0;
    assert_eq!(of(&detector).preview(&row(), &early)["confidence"], 0.0);
}

#[test]
fn results_are_nested_by_feature() {
    let fields = &mappings()["properties"];
    let of_features = json!({"type": "nested", "properties": {
        "data": {"type": "double"}, "feature_id": {"type": "keyword"}
    }});
    assert_eq!(fields["past_values"], of_features);
    assert_eq!(
        fields["expected_values"]["properties"]["value_list"],
        of_features
    );
    assert_eq!(
        fields["data_end_time"],
        json!({"type": "date", "format": "strict_date_time||epoch_millis"})
    );
}

#[test]
fn a_rule_ignores_values_below_what_was_expected() {
    let condition = json!({"feature_name": "ny", "threshold_type": "ACTUAL_IS_BELOW_EXPECTED"});
    let detector =
        detector(&json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": [condition]}]}));
    let mut below = judged(0);
    if let Some(anomaly) = &mut below.said.anomaly {
        anomaly.expected = Some(vec![1.0, 9.0]);
    }
    assert_eq!(
        of(&detector).result(&row(), &below, 5)["anomaly_grade"],
        0.0
    );
}

#[test]
fn a_rule_is_for_the_feature_that_had_most_to_do_with_it() {
    let condition = json!({"feature_name": "nx", "threshold_type": "ACTUAL_IS_BELOW_EXPECTED"});
    let detector =
        detector(&json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": [condition]}]}));
    let mut judged = judged(0);
    if let Some(anomaly) = &mut judged.said.anomaly {
        anomaly.parts = vec![0.3, 0.4];
    }
    assert_eq!(
        of(&detector).result(&row(), &judged, 5)["anomaly_grade"],
        0.75
    );
}
