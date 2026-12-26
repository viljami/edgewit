use edgewit_detector::task::Task;
use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::detectors::store::Job;

fn entry(more: Value, disabled: Option<i64>) -> Entry {
    let mut detector = json!({
        "name": "d", "time_field": "t", "indices": ["i"],
        "detection_interval": {"period": {"interval": 10, "unit": "Seconds"}}
    });
    let Value::Object(more) = more else {
        panic!("the fields are an object");
    };
    for (name, value) in more {
        detector[name] = value;
    }
    Entry {
        version: 1,
        seq_no: 0,
        detector,
        user: None,
        since: 0,
        job: Some(Job {
            enabled: 1500,
            disabled,
        }),
        live: Some(Task::new("t".into(), json!({}), None, 5)),
        past: None,
    }
}

#[rstest]
#[case::right_away(json!({}), 1500, 1500)]
#[case::before_the_next_time(json!({}), 11_499, 1500)]
#[case::at_the_next_time(json!({}), 11_500, 11_500)]
#[case::for_late_documents(json!({"window_delay": {"period": {"interval": 3, "unit": "Seconds"}}}), 11_500, 8500)]
#[case::less_often(json!({"frequency": {"period": {"interval": 20, "unit": "Seconds"}}}), 11_500, 1500)]
#[case::less_often_later(json!({"frequency": {"period": {"interval": 20, "unit": "Seconds"}}}), 21_500, 21_500)]
fn an_interval_ends_every_so_often_after_the_start(
    #[case] more: Value,
    #[case] now: i64,
    #[case] end: i64,
) {
    let detector = entry(more, None).definition().expect("a detector");
    assert_eq!(last_end(&detector, 1500, now), end);
}

#[test]
fn a_detector_is_due_once_for_each_interval_while_it_is_on() {
    let mut stored = Stored::default();
    stored.put("on", entry(json!({}), None));
    stored.put("off", entry(json!({}), Some(2000)));
    stored.put("damaged", entry(json!({"name": ""}), None));
    let mut done = HashMap::new();
    let mut at = |stored: &Stored, now: i64| -> Vec<(String, i64)> {
        let due = due(&mut done, stored, now).into_iter();
        due.map(|(id, _, end)| (id, end)).collect()
    };
    assert_eq!(at(&stored, 1500), [("on".to_owned(), 1500)]);
    assert_eq!(at(&stored, 2500), []);
    assert_eq!(at(&stored, 12_000), [("on".to_owned(), 11_500)]);
    // Off and on again within an interval, it looks anew.
    let on = stored.detectors.remove("on").expect("a detector");
    assert_eq!(at(&stored, 12_100), []);
    stored.put("on", on);
    assert_eq!(at(&stored, 12_200), [("on".to_owned(), 11_500)]);
}
