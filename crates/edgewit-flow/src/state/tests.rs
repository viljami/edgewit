use super::*;

#[test]
fn a_state_shows_its_progress_when_it_is_asked_for() {
    let state = State {
        stage: Stage::Failed,
        error: Some("no".to_owned()),
        start: Some(1),
        end: Some(2),
        resources: vec![Resource {
            workflow_step_name: "create_index".to_owned(),
            workflow_step_id: "i".to_owned(),
            resource_type: "index_name".to_owned(),
            resource_id: "x".to_owned(),
        }],
    };
    let mut shown = json!({"workflow_id": "w", "state": "FAILED", "error": "no", "resources_created": [
        {"workflow_step_name": "create_index", "workflow_step_id": "i", "resource_type": "index_name", "resource_id": "x"}
    ]});
    assert_eq!(state.show("w", false), shown);
    shown["provisioning_progress"] = "FAILED".into();
    shown["provision_start_time"] = 1.into();
    shown["provision_end_time"] = 2.into();
    assert_eq!(state.show("w", true), shown);
    assert_eq!(state.resources[0].named(), "index_name x");
}

#[test]
fn stages_have_two_names() {
    let names = [Stage::NotStarted, Stage::Provisioning, Stage::Completed]
        .map(|stage| (json!(stage), stage.progress()));
    let wanted = [
        ("NOT_STARTED", "NOT_STARTED"),
        ("PROVISIONING", "IN_PROGRESS"),
        ("COMPLETED", "DONE"),
    ];
    assert_eq!(
        names,
        wanted.map(|(state, progress)| (json!(state), progress))
    );
}
