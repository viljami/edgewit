//! `change_policy` and `retry` between the runs of ISM, as OpenSearch 3.10.1 showed the same indices after each run, and
//! the messages about errors.

use rstest::rstest;

use super::{actions::*, *};
use crate::ism::{calls::Refused, change, indices};

const WAITS: &str = "Evaluating transition conditions [index=logs-1]";
const CHANGES: &str = "Attempting to change policy to q";

/// A state that ends after nine days.
fn state(name: &str, actions: &Value, next: &str) -> Value {
    let transitions = json!([{"state_name": next, "conditions": {"min_index_age": "9d"}}]);
    json!({"name": name, "actions": actions, "transitions": transitions})
}

fn states(first: &Value, second: &str) -> Value {
    json!({"states": [first, {"name": second}]})
}

/// Waits for a rollover that five documents would start.
fn waiting() -> Value {
    json!([{"rollover": {"min_doc_count": 5}}])
}

fn failing() -> Value {
    let change = json!({"remove": {"alias": "nope", "must_exist": true}});
    json!([{"retry": {"count": 0}, "alias": {"actions": [change]}}])
}

fn change(case: &Case, body: &Value) -> Value {
    let request = change::Request::parse(body.to_string().as_bytes(), Some(json!("bea"))).unwrap();
    let changed = indices::change_policy(&case.engine, "logs-1", &request).unwrap();
    changed.render()
}

fn retry(case: &Case, state: Option<&str>) -> Value {
    let changed = indices::retry(&case.engine, "logs-1", state).unwrap();
    changed.render()
}

fn why(changed: &Value) -> &str {
    changed["failed_indices"][0]["reason"].as_str().unwrap()
}

/// What `explain` shows, without what is the same for every step.
fn shown(case: &Case) -> Value {
    let mut shown = case.managed().explain("logs-1", false);
    let all = shown.as_object_mut().unwrap();
    all.retain(|key, _| {
        !key.starts_with("index") && key != "enabled" && key != "policy_primary_term"
    });
    shown
}

#[rstest]
#[case::no_state(json!({"policy_id": "q"}))]
#[case::said_to_be_safe(json!({"policy_id": "q", "is_safe": true}))]
fn an_index_that_waits_changes_its_policy_and_waits_on(#[case] body: Value) {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    store(
        &case.engine,
        "q",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    assert_eq!(case.run()[2], "Evaluating transition conditions");
    assert_eq!(change(&case, &body)["updated_indices"], 1);
    let entered = case.managed().state.unwrap().start_time;
    case.run();
    let now = case.now.get();
    let none = json!({"failed": false, "consumed_retries": 0});
    let action = json!({
        "name": "transition", "start_time": now, "index": -1, "failed": false, "consumed_retries": 0,
        "last_retry_time": 0
    });
    let state = json!({"name": "a", "start_time": entered});
    let mut expected = json!({
        "policy_id": "q", "policy_seq_no": 1, "state": state, "action": action, "retry_info": none,
        "info": {"message": CHANGES}
    });
    assert_eq!(shown(&case), expected);
    case.run();
    expected["step"] = json!({
        "name": "attempt_transition_step", "start_time": now + 1000, "step_status": "condition_not_met"
    });
    expected["info"] = json!({"message": WAITS});
    assert_eq!(shown(&case), expected);
    let managed = case.managed();
    assert_eq!(managed.policy.unwrap().user, Some(json!("bea")));
    assert_eq!(managed.change, None);
}

#[test]
fn an_index_goes_to_the_state_that_was_asked_for() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    store(
        &case.engine,
        "q",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    change(&case, &json!({"policy_id": "q", "state": "c"}));
    case.run();
    let shown = shown(&case);
    assert_eq!(
        (&shown["transition_to"], &shown["info"]["message"]),
        (&json!("c"), &json!(CHANGES))
    );
    let refused = change(&case, &json!({"policy_id": "q"}));
    assert_eq!(
        why(&refused),
        "Cannot change policy while transitioning to new state"
    );
    case.run();
    assert!(case.managed().policy_completed);
    assert_eq!(case.managed().state.unwrap().name, "c");
}

/// The index says so when it gets there, and tells who the policy names.
#[test]
fn a_state_that_is_not_there_fails_the_policy() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    let mut new = states(&state("z", &json!([]), "c"), "c");
    new["error_notification"] = json!({
        "channel": {"id": "ops"}, "message_template": {"source": "{{ctx.index}}: {{{ctx.info.message}}}"}
    });
    store(&case.engine, "q", &new);
    let state = change(&case, &json!({"policy_id": "q", "state": "nope"}));
    assert_eq!(state["updated_indices"], 1);
    case.run();
    case.answers.borrow_mut().push(Ok(Value::Null));
    let text = "Failed to find state=nope in policy=q";
    assert_eq!(case.run()[2], text);
    let shown = shown(&case);
    assert_eq!(shown["transition_to"], "nope");
    assert_eq!(shown["retry_info"]["failed"], true);
    let title = "Index Management-ISM-Error Notification";
    let sent = json!([title, {"channel": "ops"}, format!("logs-1: {text}")]);
    assert_eq!(*case.asked.borrow(), [sent]);
    case.run();
    assert_eq!(case.asked.borrow().len(), 1, "it is told once");
}

#[test]
fn a_new_policy_without_the_current_state_fails() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    store(
        &case.engine,
        "q",
        &states(&state("z", &json!([]), "c"), "c"),
    );
    change(&case, &json!({"policy_id": "q"}));
    let since = case.managed().state.unwrap().start_time;
    case.run();
    let text = format!("Failed to find state=StateMetaData(name=a, startTime={since}) in policy=q");
    assert_eq!(case.run()[2], text);
    assert_eq!(shown(&case)["retry_info"]["failed"], true);
}

#[test]
fn a_change_waits_for_the_last_action_unless_the_state_does_the_same() {
    let case = under(&states(&state("a", &waiting(), "b"), "b"), writes);
    assert_eq!(case.run()[1], "condition_not_met");
    store(
        &case.engine,
        "other",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    store(
        &case.engine,
        "q",
        &states(&state("a", &waiting(), "c"), "c"),
    );
    change(&case, &json!({"policy_id": "other"}));
    assert_eq!(case.run()[0], "attempt_rollover");
    assert_eq!(case.managed().policy_id, "p");

    change(&case, &json!({"policy_id": "q"}));
    assert_eq!(case.run(), ["", "", CHANGES]);
    let managed = case.managed();
    assert_eq!(
        (
            managed.policy_id.as_str(),
            managed.action.unwrap().name.as_str()
        ),
        ("q", "rollover")
    );
    assert_eq!(case.run()[0], "attempt_rollover");
}

/// The policy was replaced between the request and the run.
#[test]
fn a_change_that_is_no_longer_safe_waits() {
    let case = under(&states(&state("a", &waiting(), "b"), "b"), writes);
    store(
        &case.engine,
        "q",
        &states(&state("a", &waiting(), "c"), "c"),
    );
    change(&case, &json!({"policy_id": "q"}));
    case.engine.ism().delete("q").unwrap();
    store(
        &case.engine,
        "q",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    case.run();
    assert_eq!(case.managed().policy_id, "p");
    assert!(!case.managed().change.unwrap().is_safe);
    assert_eq!(case.run()[0], "attempt_rollover");
}

#[test]
fn a_policy_that_is_gone_fails_the_change() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    store(
        &case.engine,
        "q",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    change(&case, &json!({"policy_id": "q"}));
    case.engine.ism().delete("q").unwrap();
    assert_eq!(case.run()[2], "Failed to load change policy: q");
    assert!(case.managed().failed);
}

#[test]
fn a_change_before_the_first_run_is_the_first_policy() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    store(
        &case.engine,
        "q",
        &states(&state("a", &json!([]), "c"), "c"),
    );
    let index = case.index();
    case.engine
        .ism()
        .remove(std::slice::from_ref(&index))
        .unwrap();
    case.engine.ism().add(&[index], "p").unwrap();
    change(&case, &json!({"policy_id": "q", "state": "c"}));
    assert_eq!(case.run()[2], "Successfully initialized policy: q");
    let managed = case.managed();
    assert_eq!(
        (
            managed.policy_id.as_str(),
            managed.state.unwrap().name.as_str()
        ),
        ("q", "c")
    );
    assert_eq!(managed.policy.unwrap().user, Some(json!("bea")));
}

#[test]
fn only_indices_in_the_states_of_the_filter_change() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    let asked = |state: &str| {
        let body = json!({"policy_id": "p", "include": [{"state": "x"}, {"state": state}]});
        change(&case, &body)["updated_indices"].clone()
    };
    assert_eq!((asked("b"), asked("a")), (json!(0), json!(1)));
}

#[test]
fn a_failed_action_is_tried_again() {
    let case = under(&states(&state("a", &failing(), "b"), "b"), |_| {});
    assert_eq!(
        why(&retry(&case, None)),
        "This index is not in failed state."
    );
    case.run();
    let failed = shown(&case);
    assert_eq!(failed["action"]["failed"], true);
    assert_eq!(retry(&case, None)["updated_indices"], 1);
    let mut expected = failed.clone();
    expected.as_object_mut().unwrap().remove("step");
    expected["action"]["failed"] = json!(false);
    expected["action"]["start_time"] = json!(null);
    expected["action"]["consumed_retries"] = json!(0);
    expected["info"]["message"] = json!("Pending retry of failed managed index");
    assert_eq!(shown(&case), expected);
    case.run();
    let again = shown(&case);
    assert_eq!(again["info"], failed["info"]);
    assert_eq!(again["action"]["start_time"], case.now.get());
}

#[rstest]
#[case::another_state("b", "")]
#[case::no_state("nope", "Failed to find state=nope in policy=p")]
fn a_failed_policy_goes_on_from_a_state(#[case] state_name: &str, #[case] text: &str) {
    let case = under(&states(&state("a", &failing(), "b"), "b"), |_| {});
    case.run();
    retry(&case, Some(state_name));
    let shown = shown(&case);
    assert_eq!(shown["transition_to"], state_name);
    assert_eq!(
        shown["info"]["message"],
        "Pending retry of failed managed index"
    );
    let ran = case.run();
    let managed = case.managed();
    assert_eq!(
        (managed.policy_completed, managed.failed),
        (text.is_empty(), !text.is_empty())
    );
    assert!(ran[2].contains(text), "{ran:?}");
}

#[test]
fn an_index_that_never_ran_has_nothing_to_try_again() {
    let case = under(&states(&state("a", &json!([]), "b"), "b"), |_| {});
    let index = case.index();
    case.engine
        .ism()
        .remove(std::slice::from_ref(&index))
        .unwrap();
    assert_eq!(why(&retry(&case, None)), "This index is not being managed.");
    let refused = change(&case, &json!({"policy_id": "p"}));
    assert_eq!(why(&refused), "This index is not being managed");
    case.engine.ism().add(&[index], "p").unwrap();
    assert_eq!(
        why(&retry(&case, None)),
        "This index has no metadata information"
    );
}

/// The policy goes on even when nobody can be told.
#[test]
fn a_message_that_is_not_sent_is_logged() {
    let mut policy = states(&state("a", &failing(), "b"), "b");
    policy["error_notification"] =
        json!({"channel": {"id": "gone"}, "message_template": {"source": "{{ctx.index}}"}});
    let case = under(&policy, |_| {});
    let refused = Refused {
        status: 404,
        reason: "no channel".to_owned(),
    };
    case.answers.borrow_mut().push(Err(refused));
    let logged = run_all(&case.engine, NOW + 60_000, &case);
    let text = "index [logs-1]: the error notification was not sent: no channel";
    assert_eq!(logged, [text]);
    assert!(case.managed().failed);
}

/// The state in the new policy has actions, but the old ones are done.
#[test]
fn an_index_that_waited_does_not_begin_the_new_actions() {
    let case = under(
        &states(&state("a", &json!([{"read_only": {}}]), "b"), "b"),
        |_| {},
    );
    case.run();
    case.run();
    let action = shown(&case)["action"].clone();
    let begun = case.now.get();
    assert_eq!(
        (&action["name"], &action["index"]),
        (&json!("transition"), &json!(-1))
    );
    assert_eq!(case.managed().action.unwrap().index, 1);
    case.run();
    assert_eq!(shown(&case)["action"]["start_time"], begun);

    let actions = json!([{"read_only": {}}, {"read_write": {}}, {"read_only": {}}]);
    store(&case.engine, "q", &states(&state("a", &actions, "c"), "c"));
    change(&case, &json!({"policy_id": "q"}));
    case.run();
    let changed = case.managed().action.unwrap();
    assert_eq!(
        (changed.start_time, changed.index),
        (Some(case.now.get()), 1)
    );
    case.run();
    assert_eq!(shown(&case)["info"]["message"], WAITS);
}

/// The documents of a closed index cannot be counted: the fourth try fails the policy.
#[test]
fn a_transition_that_failed_is_tried_again() {
    let transitions = json!([{"state_name": "b", "conditions": {"min_doc_count": 1}}]);
    let first = json!({"name": "a", "transitions": transitions});
    let case = under(&states(&first, "b"), |_| {});
    case.engine.close("logs-1").unwrap();
    for tries in 1..=4 {
        case.run();
        let managed = case.managed();
        assert_eq!(
            (managed.consumed_retries, managed.failed),
            (tries.min(3), tries == 4)
        );
    }
    retry(&case, None);
    case.run();
    let managed = case.managed();
    assert_eq!((managed.consumed_retries, managed.failed), (1, false));
    assert_eq!(managed.action.unwrap().start_time, Some(case.now.get()));
}
