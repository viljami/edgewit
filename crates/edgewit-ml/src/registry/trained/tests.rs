use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{model::State, task};

fn at<T>(change: impl FnOnce(At) -> T) -> T {
    let new_id = || Ok("id".to_owned());
    change(At {
        now: 7,
        node: "n",
        new_id: &new_id,
    })
}

fn learned() -> Trained {
    let body = json!({"input_data": {
        "column_metas": [{"name": "a", "column_type": "DOUBLE"}],
        "rows": [{"values": [{"column_type": "DOUBLE", "value": 1.5}]}],
    }});
    let request = edgewit_learn::request::Request::read(Algorithm::Kmeans, &body).unwrap();
    let edgewit_learn::request::Input::Rows(frame) = request.input else {
        panic!("rows")
    };
    request.parameters.train(&frame, &|| true).unwrap()
}

/// A registry with one trained model, `id`.
fn registry() -> Registry {
    let mut registry = Registry::default();
    let id = at(|at| registry.learn(learned(), at));
    assert_eq!(id.as_deref(), Ok("id"));
    registry
}

#[test]
fn a_trained_model_is_shown_without_what_it_learned() {
    let registry = registry();
    let expected = json!({"name": "KMEANS", "algorithm": "KMEANS", "model_version": "1.0.0",
        "model_state": "TRAINED", "is_hidden": false});
    assert_eq!(registry.model("id").unwrap().show(), expected);
}

#[test]
fn a_trained_model_is_kept_as_it_is() {
    let registry = registry();
    let bytes = serde_json::to_vec(&registry).unwrap();
    let read: Registry = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(read, registry);
    let model = read.model("id").unwrap();
    assert_eq!(model.learned(), Some(&learned()));
    assert_eq!(model.check_call("id", false), Ok(()));
}

type Change = fn(&mut Registry, At) -> Result<Value, Refusal>;

#[rstest]
#[case::update(
    |registry: &mut Registry, at: At| registry.update_model("id", &json!({"name": "x"}), at, &|_| Ok(())),
    403,
    "The function category KMEANS is not supported at this time."
)]
#[case::deploy(
    |registry: &mut Registry, at: At| registry.deploy("id", at),
    400,
    "The model [id] learned from rows: it is called without being deployed"
)]
#[case::call_as_a_model_for_texts(
    |registry: &mut Registry, _: At| registry.called("id", true).map(|_| Value::Null),
    400,
    "The model [id] answers rows of numbers only: call it with [input_data] or [input_query]"
)]
fn what_a_trained_model_cannot(#[case] change: Change, #[case] status: u16, #[case] reason: &str) {
    let mut registry = registry();
    let refused = at(|at| change(&mut registry, at)).unwrap_err();
    assert_eq!((refused.status, refused.reason.as_str()), (status, reason));
    let model = registry.model("id").unwrap();
    assert_eq!(
        (model.model_state, model.name.as_str()),
        (State::Trained, "KMEANS")
    );
}

#[test]
fn a_trained_model_can_be_removed() {
    let mut registry = registry();
    assert_eq!(registry.delete_model("id").unwrap()["result"], "deleted");
    assert!(registry.model("id").is_err());
}

#[test]
fn a_task_names_its_model_once_it_is_done() {
    let mut registry = Registry::default();
    let task = at(|at| registry.begin_training(Algorithm::Kmeans, "DATA_FRAME", at)).unwrap();
    let begun = registry.task(&task).unwrap();
    assert_eq!(
        (begun.state, &begun.model_id),
        (task::State::Created, &None)
    );
    at(|at| registry.end_training(&task, learned(), at)).unwrap();
    let expected = json!({"model_id": "id", "task_type": "TRAINING", "function_name": "KMEANS",
        "state": "COMPLETED", "input_type": "DATA_FRAME", "worker_node": ["n"], "create_time": 7,
        "last_update_time": 7, "is_async": true});
    assert_eq!(registry.task(&task).unwrap().show(), expected);
    assert_eq!(registry.model("id").unwrap().learned(), Some(&learned()));
}
