use rstest::rstest;

use super::*;

const MINUTE: i64 = 60_000;

fn detector(more: &Value) -> Definition {
    let mut body = json!({
        "name": "d", "time_field": "t", "indices": ["i"], "shingle_size": 2,
        "feature_attributes": [{"feature_id": "x", "feature_name": "x", "aggregation_query": {"a": {}}}],
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    Definition::parse(&body).expect("a detector")
}

fn row(at: i64, values: &[f64]) -> Row {
    Row {
        start: at * MINUTE,
        end: (at + 1) * MINUTE,
        values: values.to_vec(),
    }
}

/// A model that saw 100 rows, which go up and down between 1 and 3.
fn learnt(detector: &Definition) -> Model {
    let mut model = Model::new(detector, "m");
    for at in 0..100 {
        let value = if at % 2 == 0 { 1.0 } else { 3.0 };
        let judged = model
            .take(detector, &row(at, &[value]))
            .expect("a word on a whole row");
        assert!(judged.said.anomaly.is_none(), "row {at} is as usual");
    }
    model
}

#[test]
fn a_model_is_named_after_its_entity_as_in_opensearch() {
    let entity = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let id = "-2CjsqIBuPBldPGwucSK";
    assert_eq!(model_id(id, None), "-2CjsqIBuPBldPGwucSK_model_rcf_0");
    let one = Entity(vec![entity("host", "a")]);
    assert_eq!(
        model_id(id, Some(&one)),
        "-2CjsqIBuPBldPGwucSK_entity_RBTi1PPOEIqFg7m7QwAolg"
    );
    let two = |entities: [(String, String); 2]| model_id(id, Some(&Entity(entities.to_vec())));
    let (host, port) = (entity("host", "a"), entity("port", "1"));
    assert_eq!(two([host.clone(), port.clone()]), two([port, host]));
}

#[test]
fn a_value_far_from_the_others_is_an_anomaly_also_after_the_model_was_kept() {
    let detector = detector(&json!({}));
    let mut model = learnt(&detector);
    model.rest();
    let mut read = Model::read(&model.write().expect("a text")).expect("a model");
    assert_eq!(read.until, 100 * MINUTE);
    let judged = [&mut model, &mut read].map(|model| model.take(&detector, &row(100, &[50.0])));
    assert_eq!(judged[0], judged[1]);
    let anomaly = judged[0]
        .as_ref()
        .and_then(|judged| judged.said.anomaly.as_ref());
    assert!(anomaly.expect("an anomaly").grade > 0.9);
    assert!(Model::read("AAAA").is_err() && Model::read("!").is_err());
}

#[test]
fn a_model_follows_the_rules_that_the_detector_has_now() {
    let mut model = learnt(&detector(&json!({})));
    let rules = json!([{"action": "IGNORE_ANOMALY", "conditions": [{
        "feature_name": "x", "threshold_type": "ACTUAL_OVER_EXPECTED_MARGIN", "operator": "LTE", "value": 100
    }]}]);
    let changed = detector(&json!({"rules": rules}));
    model.follow(&changed);
    let judged = model.take(&changed, &row(100, &[50.0])).expect("a word");
    assert_eq!(judged.said.anomaly, None);
}

#[rstest]
#[case::no_document(&[])]
#[case::no_value(&[f64::NAN])]
fn a_missing_row_is_passed_over_without_an_imputation(#[case] values: &[f64]) {
    let detector = detector(&json!({}));
    let mut model = learnt(&detector);
    assert_eq!(model.take(&detector, &row(100, values)), None);
    assert_eq!(model.until, 101 * MINUTE);
}

#[rstest]
#[case::the_one_before(json!({"method": "PREVIOUS"}), 3.0)]
#[case::zero(json!({"method": "ZERO"}), 0.0)]
#[case::fixed(json!({"method": "FIXED_VALUES", "default_fill": [{"feature_name": "x", "data": 2}]}), 2.0)]
fn a_missing_row_is_filled_with_an_imputation(#[case] option: Value, #[case] expected: f64) {
    let detector = detector(&json!({"imputation_option": option}));
    let mut model = learnt(&detector);
    let judged = model.take(&detector, &row(100, &[])).expect("a word");
    assert_eq!(judged.filled, Some((vec![expected], vec![true])));
    let judged = model.take(&detector, &row(101, &[7.0])).expect("a word");
    assert_eq!(judged.filled, Some((vec![7.0], vec![false])));
}

#[test]
fn a_model_is_ready_after_32_rows() {
    let detector = detector(&json!({}));
    let mut model = Model::new(&detector, "m");
    let mut needs = vec![model.needs()];
    for at in 0..33 {
        model.take(&detector, &row(at, &[1.0]));
        needs.push(model.needs());
    }
    assert_eq!((needs[0], needs[10], needs[33]), (32, 22, 0));
}

#[rstest]
#[case::nothing_yet(32, json!({"percentage": "0%", "estimated_minutes_left": 32, "needed_shingles": 32}))]
#[case::a_quarter_is_missing(8, json!({"percentage": "75%", "estimated_minutes_left": 8, "needed_shingles": 8}))]
#[case::ready(0, json!({"percentage": "100%"}))]
fn a_profile_says_how_much_is_missing(#[case] needs: u64, #[case] expected: Value) {
    assert_eq!(progress(&detector(&json!({})), needs), expected);
}

#[test]
fn a_model_takes_more_memory_with_more_rows_in_a_point() {
    let of = |shingles: usize| bytes(&detector(&json!({"shingle_size": shingles})));
    assert_eq!((of(8), of(16)), (370_000, 610_000));
}

#[test]
fn a_forecaster_also_remembers_what_it_foresaw() {
    let body = json!({
        "name": "f", "time_field": "t", "indices": ["i"], "horizon": 10, "shingle_size": 8,
        "feature_attributes": [{"feature_name": "v", "aggregation_query": {"v": {"avg": {"field": "v"}}}}],
        "forecast_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    let forecaster = Definition::of(Purpose::Forecast, &body).expect("a forecaster");
    assert_eq!(bytes(&forecaster), 372_520);
}

#[test]
fn a_model_takes_more_memory_with_more_features() {
    let feature = |name: &str| json!({"feature_name": name, "aggregation_query": {"a": {}}});
    let two = json!({"feature_attributes": [feature("a"), feature("b")]});
    assert_eq!(bytes(&detector(&two)), 250_000);
}

#[test]
fn a_learner_follows_new_rules() {
    let feature = json!({"feature_name": "x", "threshold_type": "ACTUAL_OVER_EXPECTED_MARGIN", "value": 5.0, "operator": "LTE"});
    let rules = json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": [feature]}]});
    let mut learner = crate::learner::Learner::new(&detector(&json!({})), "m");
    let before = learner.write().expect("a text");
    learner.follow(&detector(&rules));
    assert_ne!(learner.write().expect("a text"), before);
}

#[test]
fn a_change_for_something_else_is_marked() {
    let mut detector = detector(&json!({}));
    detector.broke(7);
    assert_eq!(detector.render(9)["last_ui_breaking_change_time"], 7);
}
