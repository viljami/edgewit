//! What `_nodes/stats` counts of ingest pipelines, of scripts and of connections (ADR 0505).
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-stats/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, created, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The sections `metrics` of the one node.
async fn node(metrics: &str) -> Value {
    let answer = ok("GET", &format!("/_nodes/stats/{metrics}"), None).await;
    let nodes = answer["nodes"].as_object().expect("nodes");
    nodes.values().next().expect("a node").clone()
}

/// A count as `runs/failures`.
fn short(counted: &Value) -> String {
    assert!(counted["time_in_millis"].is_u64(), "{counted}");
    assert_eq!(counted["current"], 0, "{counted}");
    format!("{}/{}", counted["count"], counted["failed"])
}

/// What the node counted for the pipelines `a` to `d` of `prefix`: of each, and of its processors.
async fn counted(prefix: &str) -> Value {
    let stats = node("ingest").await["ingest"].take();
    assert!(stats["total"]["count"].is_u64(), "{stats}");
    let mut shown = json!({});
    for name in ["a", "b", "c", "d"] {
        let Some(pipeline) = stats["pipelines"].get(format!("{prefix}-{name}")) else {
            continue;
        };
        let processors = pipeline["processors"].as_array().expect("processors");
        let processors = processors.iter().filter_map(Value::as_object).flatten();
        let processors: Vec<String> = processors
            .map(|(name, one)| {
                let kind = one["type"].as_str().expect("a type");
                format!("{name} ({kind}) {}", short(&one["stats"]))
            })
            .collect();
        shown[name] = json!([short(pipeline), processors.join(", ").replace(prefix, "P")]);
    }
    shown
}

async fn pipeline(prefix: &str, name: &str, body: &Value) {
    let path = format!("/_ingest/pipeline/{prefix}-{name}");
    ok("PUT", &path, Some(&body.to_string())).await;
}

/// The pipelines `a`, which runs `b`, and `c`, whose failure is handled.
async fn pipelines(prefix: &str) {
    let rename = json!({"field": "zz", "target_field": "q"});
    let with = |name: &str, value: Value| {
        let mut options = rename.clone();
        options[name] = value;
        json!({"rename": options})
    };
    let first = json!({"processors": [
        {"set": {"tag": "t", "field": "x", "value": 1}},
        {"set": {"if": "ctx.n > 1", "field": "y", "value": 1}},
        with("ignore_failure", json!(true)),
        with("on_failure", json!([{"set": {"field": "e", "value": 2}}])),
        {"pipeline": {"name": format!("{prefix}-b"), "tag": "p"}},
    ]});
    let second = json!({"processors": [
        {"drop": {"if": "ctx.n == 3"}},
        {"fail": {"if": "ctx.n == 4", "message": "no"}},
        {"set": {"field": "z", "value": 1}},
    ]});
    let third = json!({
        "processors": [{"fail": {"message": "no"}}, {"set": {"field": "z", "value": 1}}],
        "on_failure": [{"set": {"field": "h", "value": 1}}],
    });
    for (name, body) in [("a", first), ("b", second), ("c", third)] {
        pipeline(prefix, name, &body).await;
    }
}

async fn clean(prefix: &str) {
    delete_index_quietly(&format!("{prefix}-i")).await;
    let path = format!("/_ingest/pipeline/{prefix}-*");
    ok("DELETE", &path, None).await;
}

#[tokio::test]
async fn a_node_counts_what_the_processors_of_its_pipelines_did() {
    let prefix = unique_name("counted");
    put_index(
        &format!("{prefix}-i"),
        Some(&json!({"settings": {"number_of_shards": 1}})),
    )
    .await;
    pipelines(&prefix).await;
    let mut steps = vec![json!(["stored", counted(&prefix).await])];
    for (name, numbers) in [("a", 1..=4), ("c", 1..=1)] {
        for n in numbers {
            let path = format!("/{prefix}-i/_doc/{name}{n}?pipeline={prefix}-{name}");
            let (status, _) = call("PUT", &path, Some(&json!({"n": n}).to_string())).await;
            let step = format!("{name} {n}: {status}");
            steps.push(json!([step, counted(&prefix).await]));
        }
    }
    let lines: Vec<String> = (1..=4)
        .map(|n| format!("{{\"index\":{{}}}}\n{{\"n\":{n}}}\n"))
        .collect();
    let lines = lines.concat();
    let path = format!("/{prefix}-i/_bulk?pipeline={prefix}-a");
    ok("POST", &path, Some(&lines)).await;
    steps.push(json!(["bulk", counted(&prefix).await]));
    let docs = json!([{"_source": {"n": 2}}]);
    let inline = json!({"processors": [{"pipeline": {"name": format!("{prefix}-b")}}]});
    for (path, body) in [
        (format!("/{prefix}-a/_simulate"), json!({"docs": docs})),
        (
            format!("/{prefix}-a/_simulate?verbose=true"),
            json!({"docs": docs}),
        ),
        (
            "/_simulate".to_owned(),
            json!({"docs": docs, "pipeline": inline}),
        ),
    ] {
        let path = format!("/_ingest/pipeline{path}");
        ok("POST", &path, Some(&body.to_string())).await;
        steps.push(json!([path.replace(&prefix, "P"), counted(&prefix).await]));
    }
    clean(&prefix).await;
    assert_json_snapshot!(steps);
}

#[tokio::test]
async fn counts_go_on_where_a_changed_pipeline_has_the_same_processors() {
    let prefix = unique_name("recounted");
    put_index(
        &format!("{prefix}-i"),
        Some(&json!({"settings": {"number_of_shards": 1}})),
    )
    .await;
    let set = |field: &str| json!({"set": {"field": field, "value": 1}});
    let sometimes = json!({"set": {"if": "true", "field": "x", "value": 1}});
    let last = json!({"index.final_pipeline": format!("{prefix}-d")});
    let path = format!("/{prefix}-i/_settings");
    ok("PUT", &path, Some(&last.to_string())).await;
    pipeline(&prefix, "d", &json!({"processors": [set("d")]})).await;
    let mut steps = Vec::new();
    for (step, processors) in [
        ("first", json!([set("a"), set("b")])),
        ("same", json!([set("a"), set("b")])),
        ("other field", json!([set("a"), set("c")])),
        ("other type", json!([set("a"), sometimes])),
        ("fewer", json!([set("a")])),
        (
            "a loop",
            json!([{"foreach": {"field": "l", "processor": {"uppercase": {"field": "_ingest._value"}}}}]),
        ),
    ] {
        pipeline(&prefix, "a", &json!({"processors": processors})).await;
        steps.push(json!([step, counted(&prefix).await]));
        let path = format!("/{prefix}-i/_doc?pipeline={prefix}-a");
        created("POST", &path, r#"{"l": ["a", "b"]}"#).await;
        steps.push(json!(["a document", counted(&prefix).await]));
    }
    clean(&prefix).await;
    assert_json_snapshot!(steps);
}

#[tokio::test]
async fn a_node_counts_compiled_scripts_and_open_connections() {
    let shown = node("script,script_cache,http,cluster_manager_throttling").await;
    let before = shown["script"]["compilations"].as_u64().expect("a number");
    let field = unique_name("f");
    let script = json!({"processors": [{"script": {"source": format!("ctx['{field}'] = 1")}}]});
    let body = json!({"pipeline": script, "docs": [{"_source": {}}]});
    ok(
        "POST",
        "/_ingest/pipeline/_simulate",
        Some(&body.to_string()),
    )
    .await;
    let after = node("script,script_cache").await;
    let compiled = after["script"]["compilations"].as_u64().expect("a number");
    assert!(compiled > before, "{before} {after}");
    let contexts = after["script_cache"]["contexts"]
        .as_array()
        .expect("a list");
    let ingest = contexts.iter().find(|one| one["context"] == "ingest");
    let ingest = ingest.expect("the context of ingest pipelines");
    assert!(ingest["compilations"].as_u64() > Some(0), "{ingest}");

    let names = |value: &Value| -> Vec<String> {
        let map = value.as_object().expect("an object");
        map.keys().cloned().collect()
    };
    let counts = [
        "cache_evictions",
        "compilation_limit_triggered",
        "compilations",
    ];
    assert_eq!(names(&after["script"]), counts);
    assert_eq!(names(&after["script_cache"]["sum"]), counts);
    let open = shown["http"]["current_open"].as_u64().expect("a number");
    let ever = shown["http"]["total_opened"].as_u64().expect("a number");
    assert!(1 <= open && open <= ever, "{shown}");
    assert_eq!(
        names(&shown["cluster_manager_throttling"]["stats"]),
        ["throttled_tasks_per_task_type", "total_throttled_tasks"]
    );
}
