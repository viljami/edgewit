use rstest::rstest;

use super::*;

fn detector(kind: &str) -> Value {
    json!({"detector_type": kind})
}

#[rstest]
#[case::as_documents_come("SINGLE_ENTITY", None, "REALTIME_SINGLE_ENTITY")]
#[case::as_documents_of_entities_come("MULTI_ENTITY", None, "REALTIME_HC_DETECTOR")]
#[case::old_documents("SINGLE_ENTITY", Some((1, 2)), "HISTORICAL_SINGLE_ENTITY")]
#[case::old_documents_of_entities("MULTI_ENTITY", Some((1, 2)), "HISTORICAL_HC_DETECTOR")]
fn a_task_is_named_after_what_it_does(
    #[case] kind: &str,
    #[case] range: Option<(i64, i64)>,
    #[case] name: &str,
) {
    assert_eq!(Task::new("t".into(), detector(kind), range, 5).kind, name);
}

#[test]
fn a_new_task_shows_what_is_known() {
    let task = Task::new("t".into(), detector("SINGLE_ENTITY"), None, 5);
    let expected = json!({
        "task_id": "t", "last_update_time": 5, "state": "CREATED", "task_progress": 0.0, "init_progress": 0.0,
        "execution_start_time": 5, "is_latest": true, "task_type": "REALTIME_SINGLE_ENTITY", "detector_id": "d",
        "detector": {"detector_type": "SINGLE_ENTITY"}
    });
    assert_eq!(task.render("d"), expected);
    assert!(task.is_on());
}

#[test]
fn a_finished_task_shows_all_of_it() {
    let mut task = Task::new("t".into(), detector("SINGLE_ENTITY"), Some((1, 2)), 5);
    task.piece = Some(2);
    task.node = Some("n".into());
    task.end(State::Finished, None, 9);
    let shown = task.render("d");
    assert_eq!(
        (
            &shown["state"],
            &shown["task_progress"],
            &shown["init_progress"]
        ),
        (&json!("FINISHED"), &json!(1.0), &json!(1.0))
    );
    assert_eq!(
        (&shown["execution_end_time"], &shown["last_update_time"]),
        (&json!(9), &json!(9))
    );
    assert_eq!(
        (&shown["current_piece"], &shown["coordinating_node"]),
        (&json!(2), &json!("n"))
    );
    assert_eq!(
        shown["detection_date_range"],
        json!({"start_time": 1, "end_time": 2})
    );
    assert!(!task.is_on());
}

#[test]
fn a_failed_task_shows_why_and_how_far_it_came() {
    let mut task = Task::new("t".into(), detector("SINGLE_ENTITY"), Some((1, 2)), 5);
    task.progress = 0.5;
    task.end(State::Failed, Some("broken".into()), 9);
    let shown = task.render("d");
    assert_eq!(
        (&shown["error"], &shown["task_progress"]),
        (&json!("broken"), &json!(0.5))
    );
}

#[test]
fn progress_counts_entities_and_the_rows_of_the_one_at_hand() {
    assert_eq!(progress((0, 1), (1, 4)).to_bits(), 0.25_f64.to_bits());
    assert_eq!(progress((1, 2), (1, 2)).to_bits(), 0.75_f64.to_bits());
}

#[rstest]
#[case::as_documents_come(false, json!([]), "REALTIME_FORECAST_SINGLE_STREAM", "CREATED")]
#[case::as_documents_of_entities_come(false, json!(["host"]), "REALTIME_FORECAST_HC_FORECASTER", "CREATED")]
#[case::once(true, json!([]), "RUN_ONCE_FORECAST_SINGLE_STREAM", "INIT_TEST")]
#[case::once_for_entities(true, json!(["host"]), "RUN_ONCE_FORECAST_HC_FORECASTER", "INIT_TEST")]
fn a_task_of_a_forecaster_has_its_own_words(
    #[case] once: bool,
    #[case] categories: Value,
    #[case] name: &str,
    #[case] state: &str,
) {
    let forecaster = json!({"forecast_interval": {}, "category_field": categories});
    let task = if once {
        Task::trial("t".into(), forecaster.clone(), 5)
    } else {
        Task::new("t".into(), forecaster.clone(), None, 5)
    };
    let mut expected = json!({
        "task_id": "t", "last_update_time": 5, "state": state, "execution_start_time": 5, "is_latest": true,
        "task_type": name, "forecaster_id": "f", "forecaster": forecaster
    });
    if !once {
        expected["task_progress"] = json!(0.0);
        expected["init_progress"] = json!(0.0);
    }
    assert_eq!(task.render("f"), expected);
    assert!(task.is_on());
}

#[rstest]
#[case::with_forecasts(State::TestComplete, None, "TEST_COMPLETE")]
#[case::without(State::InitTestFailed, Some("none"), "INIT_TEST_FAILED")]
fn a_trial_ends_without_a_time(
    #[case] state: State,
    #[case] error: Option<&str>,
    #[case] name: &str,
) {
    let mut task = Task::trial("t".into(), json!({"forecast_interval": {}}), 5);
    task.end(state, error.map(str::to_owned), 9);
    let shown = task.render("f");
    assert_eq!(shown["state"], name);
    assert_eq!(shown["last_update_time"], 9);
    assert!(shown.get("execution_end_time").is_none());
    assert_eq!(shown.get("error").and_then(Value::as_str), error);
    assert!(!task.is_on());
}
