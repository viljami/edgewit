use super::*;
use crate::alert::Origin;

fn alert(id: &str, state: State) -> Alert {
    let origin = Origin {
        monitor_id: "m1",
        monitor_version: 1,
        monitor_name: "errors",
        execution_id: "run",
        trigger_id: "t1",
        trigger_name: "many",
        severity: "1",
    };
    let mut alert = Alert::new(id.to_owned(), origin, 5);
    alert.state = state;
    alert
}

#[test]
fn a_workflow_gets_the_alerts_that_are_open() {
    let message = Message {
        action: "a1".to_owned(),
        name: "ops".to_owned(),
        channel: "c1".to_owned(),
        subject: None,
        text: "help".to_owned(),
        about: vec![0],
        fate: Fate::Ready,
    };
    let mut outcome = Outcome {
        id: "t1".to_owned(),
        name: "many".to_owned(),
        fired: true,
        error: None,
        picked: Picked::Whole,
        alerts: vec![
            alert("opened", State::Active),
            alert("over", State::Completed),
        ],
        messages: vec![message],
    };
    let noted = outcome.audited("w1");
    let noted: Vec<_> = noted
        .iter()
        .map(|alert| (alert.id.as_str(), alert.state, alert.workflow_id.as_str()))
        .collect();
    assert_eq!(noted, [("opened", State::Audit, "w1")]);
    assert_eq!((outcome.alerts, outcome.messages), (vec![], vec![]));
}
