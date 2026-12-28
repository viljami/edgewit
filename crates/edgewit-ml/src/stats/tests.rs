use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{Asked, Counts, Now};

/// A node that called one model twice, once in vain, and deployed another.
#[fixture]
fn counts() -> Counts {
    let counts = Counts::default();
    counts.count("REMOTE", None, "register", false);
    counts.count("REMOTE", Some("a"), "predict", false);
    counts.count("REMOTE", Some("a"), "predict", true);
    counts.count("text_embedding", Some("b"), "deploy", false);
    counts
}

const NOW: Now = Now {
    tasks: 1,
    models: 2,
};

fn body(body: &Value) -> Asked {
    Asked::read(body).expect("a request")
}

#[rstest]
fn a_path_without_names_asks_for_everything(counts: Counts) {
    let running = counts.begin();
    let asked = Asked::named(None).expect("a request");
    let expected = json!({
        "ml_executing_task_count": 2, "ml_request_count": 4, "ml_failure_count": 1, "ml_deployed_model_count": 2,
        "ml_circuit_breaker_trigger_count": 0,
        "algorithms": {
            "remote": {
                "predict": {"ml_action_request_count": 2, "ml_action_failure_count": 1},
                "register": {"ml_action_request_count": 1},
            },
            "text_embedding": {"deploy": {"ml_action_request_count": 1}},
        },
        "models": {
            "a": {"predict": {"ml_action_request_count": 2, "ml_action_failure_count": 1}},
            "b": {"deploy": {"ml_action_request_count": 1}},
        },
    });
    assert_eq!(counts.show(&asked, NOW), Some(expected));
    drop(running);
    let shown = counts.show(&asked, NOW).expect("numbers");
    assert_eq!(shown["ml_executing_task_count"], 1);
}

#[rstest]
#[case::one_of_a_node(Asked::named(Some("ML_Request_Count")).expect("a request"), json!({"ml_request_count": 4}), &[], &["a", "b"])]
#[case::a_level(body(&json!({"target_stat_levels": ["algorithm"]})), json!({}), &["remote", "text_embedding"], &["a", "b"])]
#[case::an_algorithm(
    body(&json!({"target_stat_levels": ["algorithm", "node"], "algorithms": ["Remote"], "node_level_stats": ["ml_failure_count"]})),
    json!({"ml_failure_count": 1}), &["remote"], &["a", "b"])]
#[case::a_model(body(&json!({"target_stat_levels": ["model"], "models": ["b"]})), json!({}), &[], &["b"])]
#[case::nothing_named(body(&json!({"x": [1]})), json!({}), &[], &["a", "b"])]
fn a_request_chooses(
    counts: Counts,
    #[case] asked: Asked,
    #[case] numbers: Value,
    #[case] algorithms: &[&str],
    #[case] models: &[&str],
) {
    let mut shown = counts.show(&asked, NOW).expect("numbers");
    let mut names = |part: &str| -> Vec<String> {
        let part = shown.as_object_mut().and_then(|shown| shown.remove(part));
        let part = part.and_then(|part| part.as_object().cloned());
        part.expect("a part").keys().cloned().collect()
    };
    assert_eq!(names("algorithms"), algorithms);
    assert_eq!(names("models"), models);
    assert_eq!(shown, numbers);
}

#[rstest]
fn actions_choose_in_algorithms_and_models(counts: Counts) {
    let asked = body(&json!({"target_stat_levels": ["action"], "actions": ["DEPLOY"]}));
    let deployed = json!({"deploy": {"ml_action_request_count": 1}});
    assert_eq!(
        counts.show(&asked, NOW),
        Some(json!({
            "algorithms": {"remote": {}, "text_embedding": deployed},
            "models": {"a": {}, "b": deployed},
        }))
    );
}

#[rstest]
fn models_that_are_gone_are_forgotten(counts: Counts) {
    let asked = body(&json!({"target_stat_levels": ["model"]}));
    counts.time("a", |times| times.add(None, 1.0, None));
    assert!(!counts.times("a").is_empty());
    counts.keep(|id| id == "b");
    assert!(counts.times("a").is_empty());
    let shown = counts.show(&asked, NOW).expect("numbers");
    assert_eq!(
        shown["models"],
        json!({"b": {"deploy": {"ml_action_request_count": 1}}})
    );
    counts.keep(|_| false);
    assert_eq!(counts.show(&asked, NOW), None);
}

#[rstest]
#[case::all(Asked::named(None).expect("a request"), &["ml_connector_count", "ml_model_count", "ml_task_index_status"], true)]
#[case::models_with_connectors(Asked::named(Some("ml_model_count,")).expect("a request"), &["ml_connector_count", "ml_model_count"], false)]
#[case::only_connectors(Asked::named(Some("ml_connector_count")).expect("a request"), &["ml_connector_count"], false)]
#[case::both_levels(Asked::named(Some("ml_task_index_status,ml_failure_count")).expect("a request"), &["ml_task_index_status"], true)]
#[case::only_nodes(Asked::named(Some("ml_failure_count")).expect("a request"), &[], true)]
#[case::the_level(body(&json!({"target_stat_levels": ["cluster"]})), &["ml_connector_count", "ml_model_count", "ml_task_index_status"], false)]
#[case::no_level(body(&json!({"cluster_level_stats": ["ml_model_count"]})), &[], true)]
fn the_cluster_has_numbers_too(
    #[case] asked: Asked,
    #[case] names: &[&str],
    #[case] asks_nodes: bool,
) {
    let numbers = [
        "ml_connector_count",
        "ml_model_count",
        "ml_task_index_status",
    ];
    let numbers = numbers.map(|name| (name.to_owned(), json!(1)));
    let shown = asked.of_cluster(numbers.into_iter().collect());
    assert_eq!(shown.keys().collect::<Vec<_>>(), names);
    assert_eq!(asked.asks_nodes(), asks_nodes);
}

#[test]
fn a_body_names_nodes() {
    assert_eq!(body(&json!({"node_ids": ["n1", "n2"]})).nodes, ["n1", "n2"]);
}

#[rstest]
#[case::level(json!({"target_stat_levels": ["nope"]}), "Wrong ML stat level")]
#[case::cluster(json!({"cluster_level_stats": ["nope"]}), "Wrong ML cluster level stat")]
#[case::node(json!({"node_level_stats": ["nope"]}), "Wrong ML node level stat")]
#[case::action_number(json!({"action_level_stats": ["nope"]}), "Wrong ML action level stat")]
#[case::action(json!({"actions": ["nope"]}), "Wrong action name")]
#[case::algorithm(json!({"algorithms": ["nope"]}), "Wrong function name")]
#[case::no_list(json!({"models": "a"}), "Failed to parse object: [models] must be a list")]
fn unknown_names_are_refused(#[case] body: Value, #[case] reason: &str) {
    let refusal = Asked::read(&body).expect_err("a refusal");
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

#[test]
fn names_that_are_no_list_cannot_be_parsed() {
    let refusal = Asked::read(&json!({"models": "m1"})).expect_err("a refusal");
    assert_eq!((refusal.status, refusal.kind), (400, "parsing_exception"));
}

#[test]
fn a_path_cannot_name_what_there_is_not() {
    let refusal = Asked::named(Some("ml_failure_count,nope")).expect_err("a refusal");
    assert_eq!(refusal.reason, "Wrong ML cluster level stat");
}
