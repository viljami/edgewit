//! Models that run inside Edgewit, from the request to the deployment.

use std::cell::Cell;

use rstest::{fixture, rstest};

use super::*;
use crate::{registry::Called, task};

struct App {
    registry: Registry,
    count: Cell<u32>,
}

impl App {
    fn run<T>(&mut self, change: impl FnOnce(&mut Registry, At) -> T) -> T {
        let new_id = || {
            self.count.set(self.count.get() + 1);
            Ok(format!("id{}", self.count.get()))
        };
        let at = At {
            now: 7,
            node: "n",
            new_id: &new_id,
        };
        change(&mut self.registry, at)
    }

    fn state(&self, task: &str) -> task::State {
        self.registry.task(task).unwrap().state
    }
}

fn wanted(id: Option<&str>) -> Registration {
    let body = json!({"name": "m", "model_id": id, "model_format": "ONNX", "url": "https://x/m.zip",
        "model_config": {"model_type": "bert", "embedding_dimension": 3, "framework_type": "huggingface_transformers"}});
    Registration::read(&body).unwrap()
}

/// The model `m`, registered by the task `id1`.
#[fixture]
fn app() -> App {
    let mut app = App {
        registry: Registry::default(),
        count: Cell::new(0),
    };
    let task = app
        .run(|registry, at| registry.accept(&wanted(Some("m")), at))
        .unwrap();
    assert_eq!(
        (task.as_str(), app.state(&task)),
        ("id1", task::State::Created)
    );
    assert!(
        app.registry.models.entries.is_empty(),
        "it is not there yet"
    );
    let id = app.run(|registry, at| registry.registered(&task, wanted(Some("m")), at));
    assert_eq!(id.as_deref(), Ok("m"));
    app
}

#[rstest]
fn a_model_is_there_when_its_task_is_done(app: App) {
    let task = app.registry.task("id1").unwrap().show();
    assert_eq!(
        (&task["state"], &task["model_id"]),
        (&json!("COMPLETED"), &json!("m"))
    );
    let model = app.registry.model("m").unwrap();
    assert_eq!(
        (model.model_state, model.model_version),
        (State::Registered, 1)
    );
}

#[rstest]
fn a_model_that_cannot_be_kept_is_refused_at_once(mut app: App) {
    let refused = app.run(|registry, at| registry.accept(&wanted(Some("m")), at));
    assert_eq!(
        refused,
        Err(Refusal::status(409, "model id 'm' already exists"))
    );
    let mut elsewhere = wanted(None);
    elsewhere.group = Some("gone".to_owned());
    let refused = app.run(|registry, at| registry.accept(&elsewhere, at));
    assert_eq!(refused.unwrap_err().status, 500);
    assert_eq!(app.registry.tasks.entries.len(), 1);
}

#[rstest]
fn a_model_is_deployed_by_a_task(mut app: App) {
    let task = app
        .run(|registry, at| registry.begin_deploy("m", at))
        .unwrap();
    assert_eq!(
        app.registry.model("m").unwrap().model_state,
        State::Registered
    );
    app.run(|registry, at| registry.deployed(&task, "m", at))
        .unwrap();
    assert_eq!(app.state(&task), task::State::Completed);
    assert_eq!(
        app.registry.task(&task).unwrap().model_id.as_deref(),
        Some("m")
    );
    let called = app.registry.called("m", false).unwrap();
    assert!(matches!(called, Called::Model(model) if model.nodes == ["n"]));
    let missing = app.run(|registry, at| registry.begin_deploy("x", at));
    assert_eq!(missing.unwrap_err().status, 404);
}

#[rstest]
fn a_deployment_that_fails_is_on_the_model_too(mut app: App) {
    let task = app
        .run(|registry, at| registry.begin_deploy("m", at))
        .unwrap();
    app.run(|registry, at| registry.failed(&task, "no \"room\"", at));
    let shown = app.registry.task(&task).unwrap().show();
    assert_eq!(
        (&shown["state"], &shown["error"]),
        (&json!("FAILED"), &json!(r#"{"n":"no \"room\""}"#))
    );
    assert_eq!(
        app.registry.model("m").unwrap().model_state,
        State::DeployFailed
    );
    let answer = app.registry.delete_model("m").unwrap();
    assert_eq!(answer["result"], "deleted");
}

#[rstest]
fn a_registration_that_fails_leaves_no_model(mut app: App) {
    let task = app
        .run(|registry, at| registry.accept(&wanted(None), at))
        .unwrap();
    app.run(|registry, at| registry.failed(&task, "why", at));
    let shown = app.registry.task(&task).unwrap().show();
    assert_eq!(
        (&shown["error"], &shown["model_id"]),
        (&json!("why"), &Value::Null)
    );
    assert_eq!(app.registry.models.entries.len(), 1);
    assert_eq!(
        app.registry.model("m").unwrap().model_state,
        State::Registered
    );
}

#[test]
fn an_answer_names_the_task() {
    assert_eq!(
        begun("t", false),
        json!({"task_id": "t", "status": "CREATED"})
    );
    let expected = json!({"task_id": "t", "task_type": "DEPLOY_MODEL", "status": "CREATED"});
    assert_eq!(begun("t", true), expected);
}

#[test]
fn a_task_says_what_the_model_does() {
    let mut app = App {
        registry: Registry::default(),
        count: Cell::new(0),
    };
    let wanted = || {
        let body = json!({"name": "m", "function_name": "text_similarity", "model_id": "m", "model_format": "ONNX",
            "url": "https://x/m.zip", "model_config": {"model_type": "bert"}});
        Registration::read(&body).unwrap()
    };
    let register = app
        .run(|registry, at| registry.accept(&wanted(), at))
        .unwrap();
    app.run(|registry, at| registry.registered(&register, wanted(), at))
        .unwrap();
    let deploy = app
        .run(|registry, at| registry.begin_deploy("m", at))
        .unwrap();
    for task in [register, deploy] {
        assert_eq!(
            app.registry.task(&task).unwrap().function_name,
            "TEXT_SIMILARITY"
        );
    }
}
