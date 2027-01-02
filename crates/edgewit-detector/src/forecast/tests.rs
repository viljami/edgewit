use super::*;
use crate::{definition::Purpose, entity::Entity, learner::Learner, result::no_data};

const MINUTE: i64 = 60_000;

fn forecaster(more: &Value) -> Definition {
    let mut body = json!({
        "name": "f", "time_field": "t", "indices": ["i"], "shingle_size": 4, "horizon": 3,
        "feature_attributes": [{"feature_id": "x", "feature_name": "X", "aggregation_query": {"a": {}}}],
        "forecast_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name] = value.clone();
    }
    Definition::of(Purpose::Forecast, &body).expect("a forecaster")
}

fn row(at: i64, values: &[f64]) -> Row {
    Row {
        start: at * MINUTE,
        end: (at + 1) * MINUTE,
        values: values.to_vec(),
    }
}

/// The value of a row that goes up and down between 10 and 30.
fn wave(at: i64) -> f64 {
    if at % 2 == 0 { 10.0 } else { 30.0 }
}

fn of<'a>(forecaster: &'a Definition, entity: Option<&'a Entity>, task: Option<&'a str>) -> Of<'a> {
    Of {
        detector: forecaster,
        id: Some("f1"),
        entity,
        model: None,
        task,
    }
}

/// A learner that saw 60 rows.
fn learnt(forecaster: &Definition) -> Learner {
    let mut learner = Learner::new(forecaster, "m");
    for at in 0..60 {
        learner.take(&of(forecaster, None, None), &row(at, &[wave(at)]), 0);
    }
    learner
}

#[test]
fn it_says_nothing_of_the_next_rows_until_it_saw_enough() {
    let forecaster = forecaster(&json!({}));
    let mut learner = Learner::new(&forecaster, "m");
    let whose = of(&forecaster, None, None);
    assert_eq!(learner.needs(), 32);
    for at in 0..100 {
        let needs = learner.needs();
        let said = learner.take(&whose, &row(at, &[wave(at)]), 7);
        assert_eq!(learner.until(), (at + 1) * MINUTE);
        if said.len() > 1 {
            assert!(at >= 31, "row {at} is too early");
            assert!(needs <= 1, "{needs} rows were still needed");
            return;
        }
        assert_eq!(said.len(), 1, "what came is always written");
    }
    panic!("it never forecasts");
}

#[test]
fn what_came_and_what_is_expected_are_documents_of_their_own() {
    let forecaster = forecaster(&json!({"category_field": ["host"]}));
    let entity = Entity(vec![("host".into(), "a".into())]);
    let whose = of(&forecaster, Some(&entity), Some("t1"));
    let said = learnt(&forecaster).take(&whose, &row(60, &[10.0]), 9);
    let about = json!({
        "forecaster_id": "f1", "schema_version": 1, "task_id": "t1",
        "data_start_time": 60 * MINUTE, "data_end_time": 61 * MINUTE,
        "execution_start_time": 9, "execution_end_time": 9,
        "entity": [{"name": "host", "value": "a"}], "entity_id": model_id("f1", Some(&entity)),
        "data_quality": said[0]["data_quality"],
    });
    let mut came = about.clone();
    came["feature_data"] = json!([{"feature_id": "x", "feature_name": "X", "data": 10.0}]);
    assert_eq!(said[0], came);
    assert_eq!(said.len(), 4, "the row, and 3 ahead");
    for (ahead, document) in (1_i64..).zip(&said[1..]) {
        let number = |name: &str| document[name].as_f64().expect("a number");
        let (value, lower) = (number("forecast_value"), number("forecast_lower_bound"));
        let upper = number("forecast_upper_bound");
        assert!(lower <= value && value <= upper, "{document}");
        assert!((value - wave(60 + ahead)).abs() < 5.0, "{document}");
        let width = number("confidence_interval_width");
        assert!((width - (upper - lower)).abs() < 0.001, "{document}");
        let mut expected = about.clone();
        expected["feature_id"] = json!("x");
        expected["horizon_index"] = json!(ahead);
        expected["forecast_data_start_time"] = json!((60 + ahead) * MINUTE);
        expected["forecast_data_end_time"] = json!((61 + ahead) * MINUTE);
        for name in [
            "forecast_value",
            "forecast_lower_bound",
            "forecast_upper_bound",
            "confidence_interval_width",
        ] {
            expected[name] = document[name].clone();
        }
        assert_eq!(*document, expected);
    }
}

#[test]
fn it_goes_on_after_it_was_kept() {
    let forecaster = forecaster(&json!({}));
    let mut learner = learnt(&forecaster);
    learner.rest();
    learner.follow(&forecaster);
    let text = learner.write().expect("a text");
    let mut read = Learner::read(Purpose::Forecast, &text).expect("a learner");
    assert_eq!((read.until(), read.needs()), (60 * MINUTE, 0));
    let whose = of(&forecaster, None, None);
    for at in 60..65 {
        let row = row(at, &[wave(at)]);
        assert_eq!(read.take(&whose, &row, 1), learner.take(&whose, &row, 1));
    }
    assert!(Foreseer::read("AAAA").is_err() && Foreseer::read("!").is_err());
}

#[test]
fn a_row_without_a_value_says_nothing_unless_something_stands_in() {
    let missing = row(60, &[]);
    let plain = forecaster(&json!({}));
    let mut learner = learnt(&plain);
    assert_eq!(
        learner.take(&of(&plain, None, None), &missing, 1),
        Vec::<Value>::new()
    );
    assert_eq!(learner.until(), 61 * MINUTE);
    let filled = forecaster(&json!({"imputation_option": {"method": "PREVIOUS"}}));
    let said = learnt(&filled).take(&of(&filled, None, None), &missing, 1);
    assert_eq!(said[0]["feature_data"][0]["data"], 30.0);
    assert_eq!(said.len(), 4);
}

#[test]
fn a_missing_row_is_an_error_with_its_times() {
    let forecaster = forecaster(&json!({}));
    let row = row(1, &[]);
    let error = no_data(Purpose::Forecast, "f1", (row.start, row.end));
    assert_eq!(
        error,
        "No data in current window between 60000 and 120000 for f1"
    );
    let expected = json!({
        "forecaster_id": "f1", "schema_version": 1, "error": error, "feature_data": [],
        "data_start_time": 60_000, "data_end_time": 120_000, "execution_start_time": 5, "execution_end_time": 5,
    });
    assert_eq!(of(&forecaster, None, None).error(&row, &error, 5), expected);
}

#[test]
fn the_mappings_know_every_field_of_the_documents() {
    let forecaster = forecaster(&json!({"category_field": ["host"]}));
    let entity = Entity(vec![("host".into(), "a".into())]);
    let whose = of(&forecaster, Some(&entity), Some("t1"));
    let mut said = learnt(&forecaster).take(&whose, &row(60, &[10.0]), 9);
    said.push(whose.error(&row(61, &[]), "none", 9));
    let known = mappings();
    for document in &said {
        for name in document.as_object().expect("an object").keys() {
            assert!(known["properties"].get(name).is_some(), "{name}");
        }
    }
}
