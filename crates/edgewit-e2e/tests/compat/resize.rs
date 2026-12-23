//! `POST /{index}/_clone/{target}`, `_split` and `_shrink`: a new index with the settings, mappings and documents of one
//! that takes no writes.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/clone/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/split/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/shrink-index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: usize = 12;

/// An index of `shards` shards with [`DOCUMENTS`] documents, every third with a routing, that takes no writes. The last
/// document is not refreshed.
pub async fn source(shards: u32, settings: Value) -> String {
    let name = unique_name("resize");
    let mut body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0, "refresh_interval": "-1"},
        "mappings": {"properties": {"n": {"type": "integer"}}},
        "aliases": {format!("{name}-al"): {}},
    });
    if let (Some(all), Value::Object(more)) = (body["settings"].as_object_mut(), settings) {
        all.extend(more);
    }
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let line = |n: usize| {
        let mut meta = json!({"_id": n.to_string()});
        if n.is_multiple_of(3) {
            meta["routing"] = format!("r{n}").into();
        }
        format!("{}\n{}\n", json!({"index": meta}), json!({"n": n}))
    };
    let first: String = (1..DOCUMENTS).map(line).collect();
    let bulk = format!("/{name}/_bulk?pipeline=_none&refresh=");
    for (lines, refresh) in [(first, "true"), (line(DOCUMENTS), "false")] {
        let written = ok("POST", &format!("{bulk}{refresh}"), Some(&lines)).await;
        assert_eq!(written["errors"], false, "{written}");
    }
    set(&name, "write", "true").await;
    name
}

async fn set(name: &str, block: &str, value: &str) {
    let body = format!(r#"{{"index.blocks.{block}": {value}}}"#);
    ok("PUT", &format!("/{name}/_settings"), Some(&body)).await;
}

pub async fn clean(names: &[&str]) {
    for name in names {
        delete_index_quietly(name).await;
    }
}

/// The settings of `name`, flat.
async fn settings(name: &str) -> Value {
    let path = format!("/{name}/_settings?flat_settings=true");
    ok("GET", &path, None).await[name]["settings"].take()
}

fn acknowledged(target: &str) -> Value {
    json!({"acknowledged": true, "shards_acknowledged": true, "index": target})
}

#[rstest]
#[case::clone("_clone", 2, None, "2")]
#[case::split("_split", 2, Some(4), "4")]
#[case::split_of_one_shard("_split", 1, Some(3), "3")]
#[case::split_into_as_many("_split", 2, Some(2), "2")]
#[case::shrink("_shrink", 4, Some(2), "2")]
#[case::shrink_to_one("_shrink", 3, None, "1")]
#[tokio::test]
async fn the_new_index_has_the_documents(
    #[case] action: &str,
    #[case] shards: u32,
    #[case] wanted: Option<u32>,
    #[case] expected: &str,
) {
    let name = source(shards, json!({})).await;
    let target = format!("{name}-new");
    let body = wanted.map(|n| json!({"settings": {"index.number_of_shards": n}}).to_string());
    let answer = ok(
        "POST",
        &format!("/{name}/{action}/{target}"),
        body.as_deref(),
    )
    .await;
    let found = ok("GET", &format!("/{target}/_search?size=0"), None).await;
    let routed = ok("GET", &format!("/{target}/_doc/3?routing=r3"), None).await;
    let plain = ok("GET", &format!("/{target}/_doc/1"), None).await;
    let of_a_routing = ok("GET", &format!("/{target}/_search?routing=r3&q=n:3"), None).await;
    let shown = settings(&target).await;
    let kept = ok("GET", &format!("/{name}/_doc/1"), None).await;
    clean(&[&name, &target]).await;
    assert_eq!(answer, acknowledged(&target));
    assert_eq!(found["hits"]["total"]["value"], DOCUMENTS, "{found}");
    assert_eq!(routed["_routing"], "r3", "{routed}");
    assert_eq!(plain["_source"], json!({"n": 1}), "{plain}");
    assert_eq!(of_a_routing["hits"]["total"]["value"], 1, "{of_a_routing}");
    assert_eq!(shown["index.number_of_shards"], expected, "{shown}");
    assert_eq!(kept["_source"], json!({"n": 1}), "{kept}");
}

/// The settings and mappings are copied, the aliases and the number of replicas are not.
#[tokio::test]
async fn the_new_index_is_like_its_source() {
    let more = json!({"refresh_interval": "7s", "priority": 3});
    let name = source(1, more).await;
    let target = format!("{name}-new");
    ok("PUT", &format!("/{name}/_clone/{target}"), None).await;
    let index = ok("GET", &format!("/{target}"), None).await;
    let shown = settings(&target).await;
    let refused = refused("PUT", &format!("/{target}/_doc/1"), Some("{}")).await;
    clean(&[&name, &target]).await;
    assert_eq!(index[&target]["aliases"], json!({}));
    assert_eq!(
        index[&target]["mappings"],
        json!({"properties": {"n": {"type": "integer"}}})
    );
    for (setting, value) in [
        ("refresh_interval", "7s"),
        ("priority", "3"),
        ("blocks.write", "true"),
        ("number_of_replicas", "1"),
    ] {
        assert_eq!(shown[format!("index.{setting}")], value, "{shown}");
    }
    assert_eq!(refused.0, 403, "{refused:?}");
}

/// A request's settings win over the copied ones, `null` for the default, and its aliases are the new index's.
#[tokio::test]
async fn the_request_changes_the_new_index() {
    let name = source(1, json!({"refresh_interval": "7s"})).await;
    let (target, alias) = (format!("{name}-new"), format!("{name}-new-al"));
    let body = json!({
        "settings": {
            "index": {"number_of_replicas": 0, "refresh_interval": null},
            "index.blocks.write": null,
            "index.mapping.total_fields.limit": 20,
        },
        "aliases": {alias.clone(): {"filter": {"term": {"n": 2}}}},
    });
    let path = format!("/{name}/_clone/{target}");
    ok("POST", &path, Some(&body.to_string())).await;
    let shown = settings(&target).await;
    let written = call("PUT", &format!("/{target}/_doc/1"), Some("{}")).await;
    let found = ok("GET", &format!("/{alias}/_search"), None).await;
    clean(&[&name, &target]).await;
    assert_eq!(shown["index.number_of_replicas"], "0", "{shown}");
    assert_eq!(shown["index.mapping.total_fields.limit"], "20", "{shown}");
    assert_eq!(shown["index.refresh_interval"], Value::Null, "{shown}");
    assert_eq!(written.0, 200, "{}", written.1);
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}

/// No template adds to the new index, and no pipeline runs over the documents.
#[tokio::test]
async fn the_new_index_is_not_changed_on_the_way() {
    let pipeline = unique_name("resize-pipeline");
    let set_p = r#"{"processors": [{"set": {"field": "p", "value": 1}}]}"#;
    ok("PUT", &format!("/_ingest/pipeline/{pipeline}"), Some(set_p)).await;
    let pipelines = json!({"default_pipeline": pipeline});
    let name = source(1, pipelines).await;
    let target = format!("{name}-new");
    let template = json!({
        "index_patterns": [target],
        "template": {
            "settings": {"index.priority": 7},
            "mappings": {"properties": {"t": {"type": "keyword"}}},
            "aliases": {format!("{name}-tpl"): {}},
        },
    });
    let template_path = format!("/_index_template/{name}");
    ok("PUT", &template_path, Some(&template.to_string())).await;
    let path = format!("/{name}/_clone/{target}");
    let open = r#"{"settings": {"index.blocks.write": null}}"#;
    ok("POST", &path, Some(open)).await;
    let index = ok("GET", &format!("/{target}"), None).await;
    let doc = ok("GET", &format!("/{target}/_doc/1"), None).await;
    let added = call("PUT", &format!("/{target}/_doc/new"), Some(r#"{"n": 1}"#)).await;
    let new = ok("GET", &format!("/{target}/_doc/new"), None).await;
    clean(&[&name, &target]).await;
    ok("DELETE", &template_path, None).await;
    ok("DELETE", &format!("/_ingest/pipeline/{pipeline}"), None).await;
    assert_eq!(added.0, 201, "{}", added.1);
    let index = &index[&target];
    assert_eq!(index["aliases"], json!({}));
    assert_eq!(index["mappings"]["properties"].get("t"), None, "{index}");
    assert_eq!(index["settings"]["index"].get("priority"), None, "{index}");
    assert_eq!(doc["_source"], json!({"n": 1}));
    assert_eq!(new["_source"], json!({"n": 1, "p": 1}));
}

#[rstest]
#[case::one_shard_is_enough("5gb", "1")]
#[case::smaller_than_a_document("1b", "4")]
#[tokio::test]
async fn a_shrink_can_say_how_big_a_shard_may_be(#[case] size: &str, #[case] shards: &str) {
    let name = source(4, json!({})).await;
    let target = format!("{name}-new");
    let body = json!({"max_shard_size": size}).to_string();
    ok("POST", &format!("/{name}/_shrink/{target}"), Some(&body)).await;
    let shown = settings(&target).await;
    clean(&[&name, &target]).await;
    assert_eq!(shown["index.number_of_shards"], shards, "{shown}");
}

#[tokio::test]
async fn an_index_that_exists_is_not_replaced() {
    let (name, other) = (source(1, json!({})).await, source(1, json!({})).await);
    let (_, answer) = call("POST", &format!("/{name}/_clone/{other}"), None).await;
    clean(&[&name, &other]).await;
    let error = &answer["error"];
    assert_eq!(error["type"], "resource_already_exists_exception");
    assert_eq!(error["index"], other);
    assert_eq!(answer["status"], 400);
}

/// The source takes no writes while it is copied, and the new index has to be writable by the copy.
#[tokio::test]
async fn the_blocks_of_the_source_decide() {
    let name = source(1, json!({})).await;
    let target = format!("{name}-new");
    let path = format!("/{name}/_clone/{target}");
    set(&name, "write", "null").await;
    let writable = refused("POST", &path, None).await;
    set(&name, "read_only", "true").await;
    let read_only = refused("POST", &path, None).await;
    let lifted = r#"{"settings": {"index.blocks.read_only": null}}"#;
    let copied = ok("POST", &path, Some(lifted)).await;
    let found = ok("GET", &format!("/{target}/_count"), None).await;
    set(&name, "read_only", "null").await;
    clean(&[&name, &target]).await;
    assert_eq!(
        writable,
        (
            500,
            "illegal_state_exception".to_owned(),
            format!(
                "index {name} must block write operations to resize index. use \"index.blocks.write=true\""
            )
        )
    );
    let blocked = format!(
        "target index [{target}] will be blocked by [index.blocks.read_only=true] which is copied from the source \
         index [{name}], this will disable metadata writes and cause the shards to be unassigned"
    );
    assert_eq!(
        read_only,
        (400, "illegal_argument_exception".to_owned(), blocked)
    );
    assert_eq!(copied, acknowledged(&target));
    assert_eq!(found["count"], DOCUMENTS);
}

#[tokio::test]
async fn a_closed_index_is_refused() {
    let name = source(1, json!({})).await;
    ok("POST", &format!("/{name}/_close"), None).await;
    let path = format!("/{name}/_clone/{name}-new");
    let answer = refused("POST", &path, None).await;
    clean(&[&name]).await;
    let expected = (
        400,
        "index_closed_exception".to_owned(),
        "closed".to_owned(),
    );
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn it_runs_as_a_task() {
    let name = source(2, json!({})).await;
    let target = format!("{name}-new");
    let path = format!(
        "/{name}/_clone/{target}?wait_for_completion=false&wait_for_active_shards=1&timeout=30s\
         &cluster_manager_timeout=30s&copy_settings=true&task_execution_timeout=1h"
    );
    let started = ok("POST", &path, None).await;
    let task = started["task"].as_str().expect("a task").to_owned();
    let path = format!("/_tasks/{task}?wait_for_completion=true&timeout=30s");
    let done = ok("GET", &path, None).await;
    let found = ok("GET", &format!("/{target}/_count"), None).await;
    clean(&[&name, &target]).await;
    assert_eq!(done["completed"], true, "{done}");
    assert_eq!(done["task"]["action"], "indices:admin/resize", "{done}");
    let description = format!("clone from [{name}] to [{target}]");
    assert_eq!(done["task"]["description"], description, "{done}");
    assert_eq!(found["count"], DOCUMENTS);
}

#[tokio::test]
async fn other_methods_are_refused() {
    let (status, answer) = call("GET", "/a/_clone/b", None).await;
    assert_eq!(status, 405);
    // OpenSearch lists the methods in another order after some of its starts.
    let refused = "Incorrect HTTP method for uri [/a/_clone/b] and method [GET], allowed: ";
    let answer = answer.to_string();
    let listed = |allowed: &str| answer.contains(&format!("{refused}{allowed}"));
    assert!(listed("[POST, PUT]") || listed("[PUT, POST]"), "{answer}");
}
