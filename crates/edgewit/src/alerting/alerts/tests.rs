use edgewit_alerting::alert::{Origin, State};

use super::*;

fn alert(id: &str, state: State) -> Alert {
    let origin = Origin {
        monitor_id: "m1",
        monitor_version: 1,
        monitor_name: "errors",
        execution_id: "x",
        trigger_id: "t1",
        trigger_name: "many",
        severity: "1",
    };
    let mut alert = Alert::new(id.to_owned(), origin, 100);
    alert.state = state;
    alert
}

#[test]
fn only_an_active_alert_can_be_acknowledged() {
    let alerts = [
        alert("a", State::Active),
        alert("b", State::Acknowledged),
        alert("c", State::Active),
    ];
    let (after, answer) = acknowledged(&alerts, &["a", "b", "z"], 200);
    assert_eq!(answer["success"], json!(["a"]));
    assert_eq!(answer["failed"].as_array().map(Vec::len), Some(2));
    assert!(answer["failed"][0]["b"]["failed_reason"].is_string());
    assert_eq!(
        answer["failed"][1]["z"]["failed_reason"],
        "Alert: z does not exist (it may have already completed)."
    );
    let states: Vec<_> = after
        .iter()
        .map(|alert| (&alert.state, alert.acknowledged_time))
        .collect();
    assert_eq!(
        states,
        [
            (&State::Acknowledged, Some(200)),
            (&State::Acknowledged, None),
            (&State::Active, None)
        ]
    );
}
