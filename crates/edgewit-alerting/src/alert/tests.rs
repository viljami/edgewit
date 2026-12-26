use rstest::rstest;

use super::*;

pub fn alert() -> Alert {
    let origin = Origin {
        monitor_id: "m1",
        monitor_version: 2,
        monitor_name: "errors",
        execution_id: "m1_x",
        trigger_id: "t1",
        trigger_name: "many",
        severity: "1",
    };
    Alert::new("al1".to_owned(), origin, 100)
}

fn in_state(state: State) -> Alert {
    Alert { state, ..alert() }
}

#[test]
fn a_new_alert_has_the_fields_of_opensearch() {
    let expected = json!({
        "id": "al1", "monitor_id": "m1", "workflow_id": "", "workflow_name": "", "associated_alert_ids": [],
        "schema_version": 6, "monitor_version": 2, "monitor_name": "errors", "execution_id": "m1_x",
        "trigger_id": "t1", "trigger_name": "many", "finding_ids": [], "related_doc_ids": [], "state": "ACTIVE",
        "error_message": null, "alert_history": [], "severity": "1", "action_execution_results": [],
        "start_time": 100, "last_notification_time": 100, "end_time": null, "acknowledged_time": null,
    });
    assert_eq!(serde_json::to_value(alert()).unwrap(), expected);
    assert_eq!(serde_json::from_value::<Alert>(expected).unwrap(), alert());
}

#[test]
fn an_alert_remembers_its_last_ten_errors() {
    let mut alert = alert();
    for at in 0..12 {
        alert.goes_on(Some(&format!("e{at}")), at);
    }
    assert_eq!(alert.state, State::Error);
    assert_eq!(alert.error_message.as_deref(), Some("e11"));
    let times: Vec<i64> = alert
        .alert_history
        .iter()
        .map(|error| error.timestamp)
        .collect();
    assert_eq!(times, [11, 10, 9, 8, 7, 6, 5, 4, 3, 2]);
    alert.goes_on(None, 20);
    assert_eq!(
        (alert.state, alert.error_message.clone()),
        (State::Active, None)
    );
    assert_eq!((alert.alert_history.len(), alert.start_time), (10, 100));
    assert_eq!(alert.last_notification_time, Some(20));
}

#[rstest]
#[case::completed(State::Completed, None)]
#[case::deleted(State::Deleted, Some("e"))]
fn an_alert_ends(#[case] state: State, #[case] error: Option<&str>) {
    let mut alert = alert();
    alert.goes_on(Some("e"), 5);
    assert!(!alert.is_over());
    alert.ends(state, 9);
    assert!(alert.is_over());
    assert_eq!(
        (alert.end_time, alert.error_message.as_deref()),
        (Some(9), error)
    );
}

#[rstest]
#[case::known(State::Acknowledged, "Alert has already been acknowledged.")]
#[case::error(State::Error, "Alert is in an error state and can't be acknowledged.")]
#[case::over(
    State::Completed,
    "Alert is already completed and can't be acknowledged."
)]
#[case::deleted(
    State::Deleted,
    "Alert is already completed and can't be acknowledged."
)]
fn only_an_active_alert_can_be_acknowledged(#[case] state: State, #[case] reason: &str) {
    assert_eq!(in_state(state).acknowledge(7), Err(reason));
}

#[test]
fn an_acknowledged_alert_knows_when() {
    let mut alert = alert();
    assert_eq!(alert.acknowledge(7), Ok(()));
    assert_eq!(
        (alert.state, alert.acknowledged_time),
        (State::Acknowledged, Some(7))
    );
}

#[test]
fn an_alert_counts_the_messages_that_waited_since_the_last() {
    let mut alert = alert();
    assert_eq!(alert.told("a1"), None);
    alert.tell("a1", Some(5));
    alert.tell("a1", None);
    alert.tell("a1", None);
    alert.tell("a2", None);
    let told = |alert: &Alert| -> Vec<(Option<i64>, u64)> {
        let told = alert.action_execution_results.iter();
        told.map(|told| (told.last_execution_time, told.throttled_count))
            .collect()
    };
    assert_eq!(told(&alert), [(Some(5), 2), (None, 1)]);
    assert_eq!((alert.told("a1"), alert.told("a2")), (Some(5), None));
    alert.tell("a1", Some(9));
    assert_eq!(told(&alert), [(Some(9), 0), (None, 1)]);
}

#[test]
fn an_alert_about_a_bucket_is_known_by_its_keys() {
    let mut alert = alert();
    assert_eq!(
        (alert.key(), &alert.model()["bucket_keys"]),
        (String::new(), &Value::Null)
    );
    let content =
        json!({"parent_bucket_path": "p", "bucket_keys": ["a", "b"], "bucket": {"doc_count": 1}});
    alert.agg_alert_content = Some(content);
    assert_eq!(alert.key(), "a#b");
    let model = alert.model();
    assert_eq!(
        (
            &model["bucket_keys"],
            &model["parent_bucket_path"],
            &model["bucket"]["doc_count"]
        ),
        (&json!("a,b"), &json!("p"), &json!(1))
    );
}

#[test]
fn alerts_are_kept_in_hidden_indices_that_can_be_searched_by_their_fields() {
    let index = index();
    assert_eq!(index["settings"]["index"]["hidden"], true);
    assert_eq!(index["mappings"]["properties"]["state"]["type"], "keyword");
}

/// A later run may complete the others; nothing looks at the same document twice.
#[rstest]
#[case::acknowledged_about_a_document(State::Acknowledged, &["1|logs"], true)]
#[case::acknowledged(State::Acknowledged, &[], false)]
#[case::open_about_a_document(State::Active, &["1|logs"], false)]
fn an_acknowledged_alert_is_over_when_it_is_about_a_document(
    #[case] state: State,
    #[case] documents: &[&str],
    #[case] expected: bool,
) {
    let mut alert = in_state(state);
    alert.related_doc_ids = documents.iter().map(ToString::to_string).collect();
    assert_eq!(alert.is_over(), expected);
}
