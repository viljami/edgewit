use rstest::rstest;
use serde_json::Value;

use super::{
    super::tests::actions::{case, store},
    *,
};
use crate::{alias::Alias, shard::Change};

/// Requests on `zs-docs`, with one document and the alias `zs-alias`, and `zs-free`, with neither, and what OpenSearch
/// 3.10.1 answered. The compat tests ask it the same list again.
const REQUESTS: &str = include_str!("requests.json");

/// 2023-11-14T22:13:20Z.
const NOW: i64 = 1_700_000_000_000;

/// Leaves out what depends on the time and the files.
fn masked(mut answer: Value) -> Value {
    let results = answer["simulate_results"].as_array_mut();
    for result in results.into_iter().flatten() {
        if result["index_uuid"].is_string() {
            result["index_uuid"] = json!("…");
        }
        let found = result.get_mut("transition_evaluation");
        for found in found.and_then(Value::as_array_mut).into_iter().flatten() {
            let kind = found["condition_type"].as_str().unwrap_or_default();
            if kind == "cron" {
                let required = found["required_value"].as_str().unwrap_or_default();
                found["required_value"] = json!(required.get(..13));
            } else if !["min_index_age", "min_size"].contains(&kind) {
                continue;
            }
            found["current_value"] = json!("…");
        }
    }
    answer
}

#[test]
fn a_simulation_answers_as_listed() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = std::sync::Arc::new(crate::catalog::Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    for name in ["zs-docs", "zs-free"] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.creation_date = u64::try_from(NOW - 1000).unwrap();
        if name == "zs-docs" {
            meta.aliases.insert("zs-alias".to_owned(), Alias::default());
        }
        engine.catalog().create(meta).unwrap();
    }
    let (_, shard) = engine.index_for("zs-docs", "1").unwrap();
    let written = shard.write("1", |_| Ok(Change::Index("{}".to_owned())));
    written.unwrap();
    engine.refresh("zs-docs").unwrap();
    let transitions = json!([{"state_name": "b", "conditions": {"min_index_age": "9d"}}]);
    let states = json!([{"name": "a", "transitions": transitions}, {"name": "b"}]);
    store(&engine, "zs-policy", &json!({"states": states}));

    let list: Vec<(String, Value)> = serde_json::from_str(REQUESTS).unwrap();
    let mut others = Vec::new();
    for (body, mut expected) in list {
        let request = Request::parse(body.as_bytes(), NOW);
        let found = request.and_then(|request| simulate(&engine, &request, NOW));
        let found = match found {
            Ok(answer) => masked(answer),
            Err(error) => crate::ism::parse::tests::told(&error),
        };
        // OpenSearch finds the indices of a pattern in no order.
        if let Some(results) = expected["simulate_results"].as_array_mut() {
            results.sort_by_key(|result| result["index_name"].to_string());
        }
        let mut sorted = found.clone();
        if let Some(results) = sorted["simulate_results"].as_array_mut() {
            results.sort_by_key(|result| result["index_name"].to_string());
        }
        if sorted != expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// What `transitions` of the state `only` find in `logs-1` at `now`.
fn found(engine: &Engine, conditions: &Value, now: i64) -> Value {
    let transitions = json!([{"state_name": "only", "conditions": conditions}]);
    let states = json!([{"name": "only", "transitions": transitions}]);
    let policy = json!({"description": "d", "default_state": "only", "states": states});
    let body = json!({"policy": policy, "indices": ["logs-1"]}).to_string();
    let request = Request::parse(body.as_bytes(), now).unwrap();
    simulate(engine, &request, now).unwrap()["simulate_results"][0].clone()
}

#[rstest]
#[case::age(json!({"min_index_age": "90m"}), "1h", "1.5h", false)]
#[case::age_that_is_met(json!({"min_index_age": "1h"}), "1h", "1h", true)]
#[case::age_of_the_state(json!({"min_state_age": "30m"}), "59.9m", "30m", true)]
#[case::a_time(
    json!({"cron": {"cron": {"expression": "0 23 * * *", "timezone": "UTC"}}}),
    "2023-11-14T23:13:20Z", "next fire at 2023-11-15T23:00:00Z", false
)]
#[case::disks(json!({"max_total_size": "1gb"}), "known only when the policy runs", "", false)]
fn a_managed_index_is_judged_by_its_entry(
    #[case] conditions: Value,
    #[case] current: &str,
    #[case] required: &str,
    #[case] met: bool,
) {
    let case = case(&json!([]), |_| {});
    let created = case.index().creation_date;
    let shown = found(
        &case.engine,
        &conditions,
        i64::try_from(created).unwrap() + 3_600_000,
    );
    assert_eq!(shown["is_managed"], true);
    let found = &shown["transition_evaluation"][0];
    let expected = (json!(current), json!(required), json!(met));
    let required = found.get("required_value").cloned().unwrap_or(json!(""));
    let found = (
        found["current_value"].clone(),
        required,
        found["condition_met"].clone(),
    );
    assert_eq!(found, expected);
    assert_eq!(shown["next_state"].is_string(), met);
}

/// It goes by the action that the index is at, and changes nothing.
#[test]
fn a_managed_index_shows_its_next_action() {
    let case = case(&json!([{"read_only": {}}, {"read_write": {}}]), |_| {});
    let next = |policy: &str| {
        let body = json!({"policy_id": policy, "indices": ["logs-1"]}).to_string();
        let request = Request::parse(body.as_bytes(), NOW).unwrap();
        simulate(&case.engine, &request, NOW).unwrap()["simulate_results"][0].clone()
    };
    assert_eq!(next("p")["current_action"], "read_only");
    assert_eq!(next("p")["next_state"], Value::Null);
    case.run();
    let before = case.managed();
    assert_eq!(next("p")["current_action"], "read_write");
    assert_eq!(case.managed(), before);

    store(&case.engine, "q", &json!({"states": [{"name": "other"}]}));
    let shown = next("q");
    assert_eq!(
        shown["error"],
        "State 'only' referenced in metadata not found in policy"
    );
    assert_eq!(shown.get("current_state"), None);
}

#[rstest]
#[case::documents(json!({"min_doc_count": 1}), Some("index_closed_exception"))]
#[case::age(json!({"min_index_age": "1ms"}), None)]
fn the_documents_of_a_closed_index_cannot_be_counted(
    #[case] conditions: Value,
    #[case] refused: Option<&str>,
) {
    let case = case(&json!([]), |_| {});
    case.engine.close("logs-1").unwrap();
    let transitions = json!([{"state_name": "s", "conditions": conditions}]);
    store(
        &case.engine,
        "q",
        &json!({"states": [{"name": "only", "transitions": transitions}, {"name": "s"}]}),
    );
    let request = Request::parse(br#"{"policy_id": "q", "indices": ["logs-1"]}"#, NOW).unwrap();
    let error = simulate(&case.engine, &request, NOW).err();
    assert_eq!(
        error.map(|error| error.kind.as_str().to_owned()).as_deref(),
        refused
    );
}
