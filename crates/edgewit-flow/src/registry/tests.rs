use serde_json::json;

use super::*;

const ID: &str = "w";

fn template(name: &str) -> Template {
    Template::parse(&json!({"name": name})).unwrap()
}

fn made(id: &str) -> Vec<Resource> {
    vec![Resource {
        workflow_step_name: "create_index".to_owned(),
        workflow_step_id: "i".to_owned(),
        resource_type: "index_name".to_owned(),
        resource_id: id.to_owned(),
    }]
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry.create(ID, template("t"), 1, 5).unwrap();
    registry
}

/// One whose workflow made `x`.
fn carried_out() -> Registry {
    let mut registry = registry();
    registry.begin(ID, 6).unwrap();
    registry.made(ID, made("x"));
    registry.end(ID, None, 7);
    registry
}

fn reason<T: std::fmt::Debug>(refused: Result<T, Refusal>) -> (u16, String) {
    let refusal = refused.unwrap_err();
    (refusal.status, refusal.reason)
}

#[test]
fn a_new_workflow_is_not_started() {
    let registry = registry();
    let template = registry.template(ID).unwrap();
    assert_eq!((template.created_time, template.last_updated_time), (5, 5));
    assert_eq!(*registry.state(ID).unwrap(), State::default());
}

#[test]
fn there_are_only_so_many() {
    let refused = registry().create("v", template("t"), 1, 5);
    let limit = "Maximum workflows limit reached: 1".to_owned();
    assert_eq!(reason(refused), (400, limit));
}

#[test]
fn what_is_missing_is_named_as_in_opensearch() {
    let mut empty = Registry::default();
    let wanted = [
        "There are no templates in the global_context",
        "Failed to get workflow status of: w",
        "There are no templates in the global context",
        "Failed to get workflow state for workflow w",
    ];
    let found = [
        reason(empty.template(ID)),
        reason(empty.state(ID)),
        reason(empty.delete(ID, false)),
        reason(empty.removable(ID)),
    ];
    assert_eq!(found, wanted.map(|text| (404, text.to_owned())));
    let mut registry = registry();
    let unknown = (
        404,
        "Failed to retrieve template (v) from global context.".to_owned(),
    );
    assert_eq!(reason(registry.template("v")), unknown);
    assert_eq!(reason(registry.replace("v", template("t"), 1)), unknown);
    assert_eq!(reason(registry.change("v", &json!({}), 1)), unknown);
    assert_eq!(reason(registry.begin("v", 1)), unknown);
    assert_eq!(reason(registry.done("v")), unknown);
    let status = (404, "Fail to find workflow status of v".to_owned());
    assert_eq!(reason(registry.state("v")), status);
}

#[test]
fn a_template_changes_until_it_is_carried_out() {
    let mut registry = registry();
    registry.replace(ID, template("u"), 6).unwrap();
    let kept = registry.template(ID).unwrap();
    assert_eq!(
        (
            kept.name.as_str(),
            kept.created_time,
            kept.last_updated_time
        ),
        ("u", 5, 6)
    );
    let mut registry = carried_out();
    let refused = reason(registry.replace(ID, template("u"), 8));
    assert_eq!(refused.0, 400);
    assert!(refused.1.starts_with(
        "The template can not be updated unless its provisioning state is NOT_STARTED: w."
    ));
    registry.change(ID, &json!({"name": "v"}), 9).unwrap();
    let kept = registry.template(ID).unwrap();
    assert_eq!((kept.name.as_str(), kept.last_updated_time), ("v", 9));
    assert_eq!(kept.last_provisioned_time, Some(6));
}

#[test]
fn a_workflow_is_carried_out_once() {
    let mut registry = registry();
    registry.begin(ID, 6).unwrap();
    let state = registry.state(ID).unwrap();
    assert_eq!((state.stage, state.start), (Stage::Provisioning, Some(6)));
    assert_eq!(
        registry.template(ID).unwrap().last_provisioned_time,
        Some(6)
    );
    let refused = reason(registry.begin(ID, 7));
    assert_eq!(refused.0, 400);
    assert!(
        refused
            .1
            .starts_with("The workflow provisioning state is IN_PROGRESS and can not be")
    );
    let refused = reason(registry.removable(ID));
    assert!(
        refused
            .1
            .starts_with("The workflow can not be deprovisioned while")
    );
    registry.end(ID, Some("no".to_owned()), 8);
    let state = registry.state(ID).unwrap();
    assert_eq!((state.stage, state.end), (Stage::Failed, Some(8)));
    assert_eq!(state.error.as_deref(), Some("no"));
}

#[test]
fn a_workflow_that_was_carried_out_can_be_again() {
    let refused = reason(registry().done(ID));
    assert!(
        refused
            .1
            .starts_with("The template can not be reprovisioned unless")
    );
    let mut registry = carried_out();
    assert_eq!(registry.state(ID).unwrap().stage, Stage::Completed);
    assert_eq!(registry.done(ID).unwrap().1, made("x"));
    registry.begin_again(ID, template("u"), 8).unwrap();
    let state = registry.state(ID).unwrap();
    assert_eq!(
        (state.stage, state.start, state.end),
        (Stage::Provisioning, Some(8), None)
    );
    assert_eq!(state.resources, made("x"));
    let kept = registry.template(ID).unwrap();
    assert_eq!((kept.name.as_str(), kept.created_time), ("u", 5));
    assert_eq!(kept.last_provisioned_time, Some(8));
    assert!(registry.done(ID).is_err());
}

#[test]
fn a_workflow_whose_node_went_away_failed() {
    let mut registry = registry();
    registry.begin(ID, 6).unwrap();
    registry.end_lost(&BTreeSet::from([ID.to_owned()]), 7);
    assert_eq!(registry.state(ID).unwrap().stage, Stage::Provisioning);
    registry.end_lost(&BTreeSet::new(), 7);
    let state = registry.state(ID).unwrap();
    assert_eq!((state.stage, state.end), (Stage::Failed, Some(7)));
    assert_eq!(state.error.as_deref(), Some(LOST));
    let mut over = carried_out();
    over.end_lost(&BTreeSet::new(), 9);
    assert_eq!(over, carried_out());
}

#[test]
fn what_is_left_is_known() {
    let mut registry = carried_out();
    assert_eq!(registry.removable(ID).unwrap(), made("x"));
    registry.removed(ID, made("y"), 9);
    let state = registry.state(ID).unwrap();
    assert_eq!((state.stage, state.end), (Stage::Completed, Some(9)));
    assert_eq!(state.resources, made("y"));
    registry.removed(ID, Vec::new(), 10);
    assert_eq!(*registry.state(ID).unwrap(), State::default());
}

#[test]
fn a_state_outlives_its_template_while_something_is_there() {
    let mut registry = carried_out();
    assert_eq!(registry.delete(ID, false).unwrap()["result"], "deleted");
    assert!(registry.template(ID).is_err());
    assert_eq!(registry.state(ID).unwrap().resources, made("x"));
    registry.removed(ID, Vec::new(), 9);
    assert!(registry.state(ID).is_err());
    assert_eq!(registry.delete(ID, false).unwrap()["result"], "not_found");
}

#[test]
fn a_state_goes_with_its_template() {
    let mut empty = registry();
    empty.delete(ID, false).unwrap();
    assert!(empty.state(ID).is_err());
    let mut cleared = carried_out();
    cleared.delete(ID, true).unwrap();
    assert!(cleared.state(ID).is_err());
    let mut running = registry();
    running.begin(ID, 6).unwrap();
    running.delete(ID, true).unwrap();
    assert!(running.state(ID).is_ok());
}
