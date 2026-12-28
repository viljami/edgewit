use rstest::rstest;
use serde_json::{Value, json};

use super::{Asked, Times, What, by_model, by_node};
use crate::{
    fields::Fields,
    model::{Model, Registration},
};

/// A model behind a connector that was deployed at 7 on the node `n1`.
fn model() -> Model {
    let body = json!({"name": "m", "function_name": "remote", "connector_id": "c"});
    let wanted = Registration::read(&body).expect("a model");
    let mut model = Model::new(wanted, "g".to_owned(), 1, 5);
    model.deploy("n1", 7);
    model
}

fn fields(value: Value) -> Fields {
    let Value::Object(fields) = value else {
        panic!("an object");
    };
    fields
}

#[test]
fn a_model_that_nobody_called_has_no_times() {
    assert_eq!(
        Times::default().show(&model(), "n2", Some(10)),
        json!({
            "model_state": "DEPLOYED", "target_worker_nodes": ["n1"], "worker_nodes": ["n1"],
            "memory_size_estimation_cpu": 10,
        })
    );
    let mut registered = model();
    registered.nodes.clear();
    let shown = Times::default().show(&registered, "n2", None);
    assert_eq!(shown["worker_nodes"], json!(["n2"]));
    assert_eq!(shown.get("memory_size_estimation_cpu"), None);
}

/// The percentiles are between two calls, as Apache's `Percentile` with the way of `R_7` has them in OpenSearch.
#[test]
fn times_are_summed_up() {
    let mut times = Times::default();
    times.add(Some(7), 4.0, Some(3.0));
    times.add(Some(7), 2.0, Some(1.0));
    times.add(Some(7), 9.0, None);
    let shown = times.show(&model(), "n1", None);
    assert_eq!(
        shown["model_inference_stats"],
        json!({"count": 2, "max": 3.0, "min": 1.0, "average": 2.0, "p50": 2.0, "p90": 2.8, "p99": 2.98})
    );
    assert_eq!(
        shown["predict_request_stats"],
        json!({"count": 3, "max": 9.0, "min": 2.0, "average": 5.0, "p50": 4.0, "p90": 8.0, "p99": 8.9})
    );
}

#[test]
fn a_percentile_is_between_the_two_calls_around_it() {
    let mut times = Times::default();
    for millis in [8.0, 1.0, 4.0, 2.0] {
        times.add(Some(7), millis, None);
    }
    let shown = times.show(&model(), "n1", None);
    assert_eq!(shown["predict_request_stats"]["p50"], json!(3.0));
}

#[test]
fn only_the_last_hundred_calls_count() {
    let mut times = Times::default();
    for millis in 1..=101 {
        times.add(Some(7), f64::from(millis), None);
    }
    let shown = times.show(&model(), "n1", None);
    let requests = &shown["predict_request_stats"];
    assert_eq!(
        (&requests["count"], &requests["min"], &requests["max"]),
        (&json!(100), &json!(2.0), &json!(101.0))
    );
}

#[test]
fn a_new_deployment_begins_anew() {
    let mut times = Times::default();
    assert!(times.is_empty());
    times.add(Some(6), 4.0, None);
    assert!(!times.is_empty());
    assert_eq!(
        times
            .show(&model(), "n1", None)
            .get("predict_request_stats"),
        None
    );
    times.add(Some(7), 2.0, None);
    let shown = times.show(&model(), "n1", None);
    assert_eq!(shown["predict_request_stats"]["max"], 2.0);
}

#[rstest]
#[case::everything(Asked::named(What::Everything, None), [true, true], [true, true])]
#[case::models(Asked::named(What::Models, None), [true, true], [false, false])]
#[case::a_model(Asked::named(What::Models, Some("a,x")), [true, false], [false, false])]
#[case::tasks(Asked::named(What::Tasks, None), [false, false], [true, true])]
#[case::a_task(Asked::named(What::Tasks, Some("b")), [false, false], [false, true])]
#[case::nothing(Asked::read(&json!({})).expect("a request"), [false, false], [false, false])]
#[case::all_models(Asked::read(&json!({"return_all_models": true})).expect("a request"), [true, true], [false, false])]
#[case::ids(Asked::read(&json!({"model_ids": ["b"], "task_ids": ["a"]})).expect("a request"), [false, true], [true, false])]
#[case::all_tasks(Asked::read(&json!({"return_all_tasks": true})).expect("a request"), [false, false], [true, true])]
fn a_request_chooses(#[case] asked: Asked, #[case] models: [bool; 2], #[case] tasks: [bool; 2]) {
    assert_eq!(["a", "b"].map(|id| asked.wants_model(id)), models);
    assert_eq!(["a", "b"].map(|id| asked.wants_task(id)), tasks);
}

#[test]
fn a_body_names_nodes() {
    let asked = Asked::read(&json!({"node_ids": ["n1"]})).expect("a request");
    assert_eq!(asked.nodes, ["n1"]);
}

#[test]
fn there_are_two_views() {
    let models = fields(
        json!({"a": {"model_state": "DEPLOYED", "worker_nodes": ["n1"], "target_worker_nodes": ["n1"]}}),
    );
    let tasks = fields(json!({"t": {"model_id": "a"}, "u": {}}));
    assert_eq!(
        by_node("n1", models.clone(), tasks.clone()),
        Some(json!({"nodes": {"n1": {"models": models, "tasks": tasks}}}))
    );
    assert_eq!(
        by_model("n1", models.clone(), tasks),
        Some(json!({"models": {"a": {
            "worker_nodes": ["n1"], "target_worker_nodes": ["n1"],
            "nodes": {"n1": {"model_state": "DEPLOYED"}}, "tasks": {"t": {"model_id": "a"}},
        }}}))
    );
    assert_eq!(
        by_node("n1", models.clone(), Fields::new()),
        Some(json!({"nodes": {"n1": {"models": models}}}))
    );
    assert!(by_model("n1", models, Fields::new()).is_some());
}

#[test]
fn a_node_without_models_and_tasks_says_nothing() {
    assert_eq!(by_node("n1", Fields::new(), Fields::new()), None);
    assert_eq!(by_model("n1", Fields::new(), Fields::new()), None);
}
