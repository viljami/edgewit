use std::cell::Cell;

use rstest::rstest;

use super::{tasks::MAX_TASKS, *};

/// A registry, and ids that count up.
#[derive(Default)]
struct App {
    registry: Registry,
    ids: Cell<u32>,
    now: i64,
}

fn trusted(connector: &Connector) -> Result<(), Refusal> {
    let urls = connector.urls()?;
    if urls.iter().all(|url| url.starts_with("https://good/")) {
        return Ok(());
    }
    Err(Refusal::bad("not trusted"))
}

impl App {
    fn run<T>(&mut self, change: impl FnOnce(&mut Registry, At) -> T) -> T {
        self.now += 1;
        let ids = &self.ids;
        let new_id = || {
            ids.set(ids.get() + 1);
            Ok(format!("id{}", ids.get()))
        };
        let at = At {
            now: self.now,
            node: "n",
            new_id: &new_id,
        };
        change(&mut self.registry, at)
    }

    fn connect(&mut self, changes: &Value) -> Result<Value, Refusal> {
        let mut body = connector("https://good/");
        for (name, value) in changes.as_object().unwrap() {
            body[name] = value.clone();
        }
        self.run(|registry, at| registry.create_connector(&body, at, &trusted))
    }

    fn register(&mut self, changes: &Value, deploy: bool) -> Result<Value, Refusal> {
        let mut body = json!({"name": "m", "function_name": "remote", "model_id": "m1"});
        for (name, value) in changes.as_object().unwrap() {
            body[name] = value.clone();
        }
        self.run(|registry, at| registry.register(&body, deploy, at, &trusted))
    }

    fn group(&mut self, body: &Value) -> Result<Value, Refusal> {
        self.run(|registry, at| registry.create_group(body, at))
    }

    fn update_model(&mut self, body: &Value) -> Result<Value, Refusal> {
        self.run(|registry, at| registry.update_model("m1", body, at, &trusted))
    }
}

fn connector(url: &str) -> Value {
    json!({"name": "c", "version": 1, "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": url}]})
}

/// One with the connector `c` and the model `m1`.
fn app() -> App {
    let mut app = App::default();
    app.connect(&json!({"connector_id": "c"})).unwrap();
    app.register(&json!({"connector_id": "c"}), false).unwrap();
    app
}

#[test]
fn a_connector_is_kept_under_its_id() {
    let mut app = App::default();
    assert_eq!(
        app.connect(&json!({"connector_id": "my-id"})),
        Ok(json!({"connector_id": "my-id"}))
    );
    assert_eq!(app.connect(&json!({})), Ok(json!({"connector_id": "id1"})));
    let shown = app.registry.connector("my-id").unwrap().show();
    assert_eq!(
        (&shown["created_time"], &shown["last_updated_time"]),
        (&json!(1), &json!(1))
    );
}

#[test]
fn a_dry_run_keeps_nothing() {
    let mut app = App::default();
    let answer = app.connect(&json!({"dry_run": true, "name": null}));
    assert_eq!(answer, Ok(json!({"connector_id": "dryRunConnector"})));
    assert_eq!(app.registry, Registry::default());
}

#[rstest]
#[case::taken(json!({"connector_id": "c"}), Refusal::status(409, "connector id 'c' already exists"))]
#[case::bad_id(
    json!({"connector_id": "-c"}),
    Refusal::bad(
        "connector id must contain only letters, digits, underscores, and hyphens, and must start with a letter or digit"
    )
)]
#[case::not_trusted(connector("https://bad/"), Refusal::bad("not trusted"))]
fn a_connector_that_cannot_be_kept_is_refused(#[case] changes: Value, #[case] refusal: Refusal) {
    assert_eq!(app().connect(&changes), Err(refusal));
}

#[test]
fn a_connector_is_updated() {
    let mut app = app();
    let mut update = |id: &str, body: Value| {
        app.run(|registry, at| registry.update_connector(id, &body, at, &trusted))
    };
    let answer = update("c", json!({"name": "z"})).unwrap();
    assert_eq!(
        (&answer["_index"], &answer["_version"], &answer["result"]),
        (&json!(CONNECTORS), &json!(2), &json!("updated"))
    );
    let bad = connector("https://bad/");
    assert_eq!(update("c", bad), Err(Refusal::bad("not trusted")));
    let missing = "Failed to find connector with the provided connector id: x";
    assert_eq!(update("x", json!({})), Err(Refusal::status(404, missing)));
    let shown = app.registry.connector("c").unwrap().show();
    assert_eq!(
        (&shown["name"], &shown["last_updated_time"]),
        (&json!("z"), &json!(3))
    );
}

#[test]
fn a_connector_in_use_stays() {
    let mut app = app();
    let reason =
        "1 models are still using this connector, please delete or update the models first: [m1]";
    assert_eq!(
        app.registry.delete_connector("c"),
        Err(Refusal::status(409, reason))
    );
    app.registry.delete_model("m1").unwrap();
    assert_eq!(
        app.registry.delete_connector("c").unwrap()["result"],
        "deleted"
    );
    assert_eq!(
        app.registry.delete_connector("c").unwrap()["result"],
        "not_found"
    );
}

#[test]
fn models_of_one_name_share_a_group() {
    let mut app = app();
    let answer = app.register(
        &json!({"connector": connector("https://good/"), "model_id": null, "description": "d"}),
        true,
    );
    assert_eq!(
        answer,
        Ok(json!({"task_id": "id4", "status": "CREATED", "model_id": "id3"}))
    );
    let model = app.registry.model("id3").unwrap();
    assert_eq!(
        (model.model_version, model.model_state),
        (2, State::Deployed)
    );
    let first = app.registry.model("m1").unwrap();
    assert_eq!(
        (first.model_version, first.model_state),
        (1, State::Registered)
    );
    assert_eq!(first.model_group_id, model.model_group_id);
    let expected = json!({"name": "m", "latest_version": 2, "access": "public", "created_time": 2,
        "last_updated_time": 3});
    let group = app.registry.group(&model.model_group_id).unwrap();
    assert_eq!(group.show(), expected);
    let expected = json!({"model_id": "id3", "task_type": "REGISTER_MODEL", "function_name": "REMOTE",
        "state": "COMPLETED", "worker_node": ["n"], "create_time": 3, "last_update_time": 3, "is_async": false});
    assert_eq!(app.registry.task("id4").unwrap().show(), expected);
}

#[rstest]
#[case::no_connector(json!({"connector_id": "nope"}), Refusal::status(404, "Failed to find connector:nope"))]
#[case::not_trusted(json!({"connector": connector("https://bad/")}), Refusal::bad("not trusted"))]
#[case::no_group(
    json!({"connector_id": "c", "model_id": null, "model_group_id": "nope"}),
    Refusal::new(500, "m_l_resource_not_found_exception", "Model Group Response is empty for nope")
)]
#[case::taken(json!({"connector_id": "c"}), Refusal::status(409, "model id 'm1' already exists"))]
fn a_model_that_cannot_be_kept_is_refused(#[case] changes: Value, #[case] refusal: Refusal) {
    assert_eq!(app().register(&changes, false), Err(refusal));
}

#[test]
fn groups_have_names_of_their_own() {
    let mut app = App::default();
    let made = app.group(&json!({"name": "g", "description": "d"}));
    assert_eq!(
        made,
        Ok(json!({"model_group_id": "id1", "status": "CREATED"}))
    );
    let taken =
        Refusal::bad("The name you provided is already being used by a model group with ID: id1.");
    assert_eq!(app.group(&json!({"name": "g"})), Err(taken.clone()));
    let nameless = Refusal::new(
        500,
        "null_pointer_exception",
        "model group name must not be null",
    );
    assert_eq!(app.group(&json!({})), Err(nameless));

    app.group(&json!({"name": "h"})).unwrap();
    let mut update =
        |id: &str, body: Value| app.run(|registry, at| registry.update_group(id, &body, at));
    assert_eq!(update("id2", json!({"name": "g"})), Err(taken));
    let missing = "Failed to find model group with the provided model group id: x";
    assert_eq!(update("x", json!({})), Err(Refusal::status(404, missing)));
    let updated = json!({"status": "Updated"});
    assert_eq!(
        update("id1", json!({"name": "g", "description": "e"})),
        Ok(updated)
    );
    let shown = app.registry.group("id1").unwrap().show();
    assert_eq!(
        (&shown["description"], &shown["last_updated_time"]),
        (&json!("e"), &json!(7))
    );
}

#[test]
fn a_group_with_models_stays() {
    let mut app = app();
    let group = app.registry.model("m1").unwrap().model_group_id.clone();
    let reason = "Cannot delete the model group when it has associated model versions";
    assert_eq!(
        app.registry.delete_group(&group),
        Err(Refusal::status(409, reason))
    );
    app.registry.delete_model("m1").unwrap();
    assert_eq!(
        app.registry.delete_group(&group).unwrap()["result"],
        "deleted"
    );
}

#[test]
fn a_model_moves_to_another_group() {
    let mut app = app();
    let group = app.group(&json!({"name": "g"})).unwrap()["model_group_id"].clone();
    let answer = app.update_model(&json!({"model_group_id": group})).unwrap();
    assert_eq!(
        (&answer["_index"], &answer["_version"]),
        (&json!(MODELS), &json!(2))
    );
    let model = app.registry.model("m1").unwrap().show();
    assert_eq!(
        (&model["model_group_id"], &model["model_version"]),
        (&group, &json!("1"))
    );
    app.update_model(&json!({"model_group_id": group})).unwrap();
    let group = app.registry.group(group.as_str().unwrap()).unwrap();
    assert_eq!(group.latest_version, 1);
    let reason = "Failed to find the model group with the provided model group id in the update model input, \
                  MODEL_GROUP_ID: nope";
    assert_eq!(
        app.update_model(&json!({"model_group_id": "nope"})),
        Err(Refusal::status(404, reason))
    );
    assert_eq!(
        app.update_model(&json!({"connector_id": "nope"})),
        Err(Refusal::status(404, "Failed to find connector:nope"))
    );
}

#[test]
fn a_model_is_deployed_and_undeployed() {
    let mut app = app();
    assert!(app.registry.called("m1", true).is_ok());
    assert_eq!(app.registry.called("m1", false).unwrap_err().status, 400);
    let answer = app.run(|registry, at| registry.deploy("m1", at)).unwrap();
    let expected = json!({"task_id": "id3", "task_type": "DEPLOY_MODEL", "status": "COMPLETED"});
    assert_eq!(answer, expected);
    let task = app.registry.task("id3").unwrap().show();
    assert_eq!(
        (&task["task_type"], &task["is_async"]),
        (&json!("DEPLOY_MODEL"), &json!(true))
    );
    let Called::Connector(connector) = app.registry.called("m1", false).unwrap() else {
        panic!("not a connector");
    };
    assert_eq!(connector.name, "c");
    let reason = "Model cannot be deleted in deploying or deployed state. Try undeploy model first then delete";
    assert_eq!(
        app.registry.delete_model("m1"),
        Err(Refusal::status(400, reason))
    );

    let answer = app.run(|registry, at| registry.undeploy("m1", at));
    assert_eq!(answer, Ok(json!({"n": {"stats": {"m1": "undeployed"}}})));
    let listed = json!({"model_ids": ["m1", "x"]});
    let answer = app.run(|registry, at| registry.undeploy_listed(&listed, at));
    let expected = json!({"n": {"stats": {"m1": "not_found", "x": "not_found"}}});
    assert_eq!(answer, Ok(expected));
    let none = app.run(|registry, at| registry.undeploy_listed(&Value::Null, at));
    assert_eq!(
        none,
        Err(Refusal::bad("Must set specific model ids to undeploy"))
    );
    assert_eq!(
        app.registry.delete_model("m1").unwrap()["result"],
        "deleted"
    );
}

#[test]
fn what_is_not_there_is_not_found() {
    let mut app = App::default();
    let no_model = Refusal::status(404, "Failed to find model");
    assert_eq!(app.registry.delete_model("x"), Err(no_model.clone()));
    let deployed = app.run(|registry, at| registry.deploy("x", at));
    assert_eq!(deployed, Err(no_model.clone()));
    let undeployed = app.run(|registry, at| registry.undeploy("x", at));
    assert_eq!(undeployed, Err(no_model));
    let no_task = Refusal::status(404, "Failed to find task");
    assert_eq!(app.registry.task("x"), Err(no_task));
    assert_eq!(app.registry.delete_task("x")["result"], "not_found");
}

#[test]
fn the_oldest_tasks_are_forgotten() {
    let mut app = app();
    for _ in 0..MAX_TASKS {
        app.run(|registry, at| registry.deploy("m1", at)).unwrap();
    }
    assert_eq!(app.registry.tasks.entries.len(), MAX_TASKS);
    assert!(app.registry.task("id2").is_err());
    assert!(app.registry.task("id3").is_ok());
}

#[test]
fn a_registry_is_read_as_it_was_written() {
    let mut app = app();
    app.register(
        &json!({"connector": connector("https://good/"), "model_id": "m2"}),
        true,
    )
    .unwrap();
    let written = serde_json::to_string(&app.registry).unwrap();
    assert_eq!(
        serde_json::from_str::<Registry>(&written).unwrap(),
        app.registry
    );
}

#[test]
fn a_model_is_registered_in_the_group_that_it_names() {
    let mut app = app();
    let group = app.group(&json!({"name": "g"})).unwrap()["model_group_id"].clone();
    let model = json!({"connector_id": "c", "model_id": "m2", "model_group_id": group});
    app.register(&model, false).unwrap();
    assert_eq!(app.registry.model("m2").unwrap().model_group_id, group);
}

#[test]
fn a_kind_has_a_most() {
    let mut app = app();
    let connector = app.registry.connector("c").unwrap().clone();
    for count in 1..crate::table::MAX - 1 {
        app.registry
            .connectors
            .put(&format!("c{count}"), connector.clone());
    }
    app.connect(&json!({"connector_id": "last"})).unwrap();
    let refused = Refusal::bad("There can be at most 10000 connectors");
    assert_eq!(app.connect(&json!({"connector_id": "more"})), Err(refused));
}
