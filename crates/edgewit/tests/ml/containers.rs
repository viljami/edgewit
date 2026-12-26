//! The memory of agents (ADR 0353), with the answers of OpenSearch 3.10.1. The model that learns is [`super::remembering`];
//! what a text means is how long it is.

use std::time::Duration;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const API: &str = "/_plugins/_ml/memory_containers";

/// The container `box`, which learns facts about each `user`.
#[fixture]
async fn learning(#[future(awt)] app: App) -> App {
    app.model().await;
    let connector = json!({
        "name": "thinker", "description": "Learns", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/remember"),
            "headers": {"Authorization": "Bearer ${credential.key}"},
            "request_body": "{\"system\": \"${parameters.system_prompt}\", \"user\": \"${parameters.user_prompt}\"}",
        }],
    });
    app.model_of("thinker", ("thinker", connector)).await;
    make(
        &app,
        "box",
        json!({
            "index_prefix": "notes", "use_system_index": false, "llm_id": "thinker",
            "embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "m", "embedding_dimension": 3,
            "strategies": [{"id": "sem", "type": "SEMANTIC", "namespace": ["user"]}],
        }),
    )
    .await;
    app
}

async fn make(app: &App, id: &str, configuration: Value) {
    let body = json!({"name": id, "memory_container_id": id, "configuration": configuration});
    let made = app.done(&format!("POST {API}/_create"), body).await;
    assert_eq!(
        made,
        json!({"memory_container_id": id, "status": "created"})
    );
}

/// Has `box` learn from what `user` says: the answer.
async fn tell(app: &App, user: &str, text: &str) -> Value {
    let message = json!({"role": "user", "content": [{"type": "text", "text": text}]});
    let body = json!({"messages": [message], "namespace": {"user": user}, "infer": true});
    app.done(&format!("POST {API}/box/memories"), body).await
}

/// The memories of the type `kind` that `box` has, when they are `count`.
async fn memories(app: &App, kind: &str, count: usize) -> Vec<Value> {
    let search = json!({"query": {"match_all": {}}, "sort": ["created_time"], "size": 100});
    let request = format!("POST {API}/box/memories/{kind}/_search");
    for _ in 0..200 {
        let found = app.done(&request, search.clone()).await;
        let hits = found["hits"]["hits"].as_array().expect("hits");
        if hits.len() == count {
            return hits.iter().map(|hit| hit["_source"].clone()).collect();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no {count} memories in {kind}")
}

#[rstest]
#[tokio::test]
async fn a_container_is_made_changed_and_removed(#[future(awt)] app: App) {
    make(&app, "a", json!({"index_prefix": "x"})).await;
    let one = format!("{API}/a");
    let mut shown = app.seen(&one).await;
    assert_eq!(shown["created_time"], shown["last_updated_time"]);
    shown["created_time"] = json!(1);
    shown["last_updated_time"] = json!(1);
    let expected = json!({
        "name": "a", "created_time": 1, "last_updated_time": 1,
        "configuration": {
            "index_prefix": "x", "disable_history": false, "disable_session": false,
            "use_system_index": true,
        },
    });
    assert_eq!(shown, expected);
    let changed = app
        .done(&format!("PUT {one}"), json!({"description": "Notes"}))
        .await;
    assert_eq!(
        (&changed["result"], &changed["_version"]),
        (&json!("updated"), &json!(2))
    );
    for method in ["GET", "POST"] {
        let search = json!({"query": {"match": {"description": "notes"}}});
        let found = app.done(&format!("{method} {API}/_search"), search).await;
        assert_eq!(found["hits"]["hits"][0]["_id"], "a");
    }
    let (status, gone) = app
        .call(&format!("DELETE {one}?delete_memories=working"), None)
        .await;
    assert_eq!((status, &gone["result"]), (200, &json!("deleted")));
    let (status, answer) = app.call(&format!("GET {one}"), None).await;
    let why = "Failed to find memory container with the provided memory container id: a";
    assert_eq!((status, reason(&answer)), (404, why));
    let left = |kind: &str| format!("HEAD /.plugins-ml-am-x-memory-{kind}");
    assert_eq!(app.call(&left("sessions"), None).await.0, 200);
    assert_eq!(app.call(&left("working"), None).await.0, 404);
}

#[rstest]
#[tokio::test]
async fn a_container_learns_facts_and_changes_them(#[future(awt)] learning: App) {
    let told = tell(&learning, "bob", "Bob likes tea").await;
    let session = told["session_id"].as_str().expect("a conversation");
    let facts = memories(&learning, "long-term", 1).await;
    assert_eq!(facts[0]["memory"], "Bob likes tea");
    assert_eq!(facts[0]["namespace"], json!({"user": "bob"}));
    let session = learning
        .seen(&format!("{API}/box/memories/sessions/{session}"))
        .await;
    assert_eq!(session["summary"], "1 messages");

    // A fact of somebody else is not compared with it.
    tell(&learning, "eve", "Eve naps").await;
    memories(&learning, "history", 2).await;
    tell(&learning, "bob", "UPD Bob loves coffee").await;
    let history = memories(&learning, "history", 3).await;
    assert_eq!(history[2]["action"], "UPDATE");
    assert_eq!(history[2]["before"], json!({"memory": "Bob likes tea"}));
    assert_eq!(history[2]["after"], json!({"memory": "Bob loves coffee"}));
    let search = json!({"query": "Bob loves coffee", "namespace": {"user": "bob"}});
    for path in ["_semantic_search", "_hybrid_search"] {
        let request = format!("POST {API}/box/memories/long-term/{path}");
        let found = learning.done(&request, search.clone()).await;
        let hits = found["hits"]["hits"].as_array().expect("hits");
        assert_eq!(hits.len(), 1, "{path}: {found}");
        assert_eq!(hits[0]["_source"]["memory"], "Bob loves coffee");
        assert_eq!(hits[0]["_source"]["memory_embedding"], Value::Null);
    }
    tell(&learning, "bob", "DEL it").await;
    memories(&learning, "history", 4).await;
    let facts = memories(&learning, "long-term", 1).await;
    assert_eq!(facts[0]["memory"], "Eve naps");
}

#[rstest]
#[tokio::test]
async fn the_history_says_why_nothing_was_learned(#[future(awt)] learning: App) {
    tell(&learning, "bob", "NOTHING USEFUL").await;
    let history = memories(&learning, "history", 1).await;
    assert_eq!(history[0]["error"], "The model did not answer with [facts]");
    memories(&learning, "long-term", 0).await;
}

#[rstest]
#[tokio::test]
async fn a_fact_that_changes_is_found_by_what_it_means_then(#[future(awt)] learning: App) {
    tell(&learning, "bob", "Bob likes tea").await;
    memories(&learning, "long-term", 1).await;
    let base = format!("{API}/box/memories/long-term");
    let search = json!({"query": {"match_all": {}}});
    let found = learning.done(&format!("GET {base}/_search"), search).await;
    let id = found["hits"]["hits"][0]["_id"].as_str().expect("an id");
    let one = format!("{base}/{id}");
    let change = json!({"memory": "Tea"});
    learning.done(&format!("PUT {one}"), change).await;
    let fact = learning.seen(&one).await;
    assert_eq!(fact["memory"], "Tea");
    assert_eq!(fact["memory_embedding"], json!([3.0, 0.5, -1.25]));
    let (status, gone) = learning.call(&format!("DELETE {one}"), None).await;
    assert_eq!((status, &gone["result"]), (200, &json!("deleted")));
    let (status, answer) = learning.call(&format!("GET {one}"), None).await;
    assert_eq!((status, reason(&answer)), (404, "Memory not found"));
}

#[rstest]
#[tokio::test]
async fn a_conversation_goes_on(#[future(awt)] app: App) {
    make(&app, "box", json!({})).await;
    let add = format!("POST {API}/box/memories");
    let body =
        |text: &str| json!({"structured_data": {"n": text}, "namespace": {"session_id": "s"}});
    let first = app.done(&add, body("1")).await;
    assert_eq!(first["session_id"], "s");
    let one = format!("{API}/box/memories/sessions/s");
    let began = app.seen(&one).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    app.done(&add, body("2")).await;
    let goes_on = app.seen(&one).await;
    assert_eq!(began["created_time"], goes_on["created_time"]);
    assert!(began["last_updated_time"].as_i64() < goes_on["last_updated_time"].as_i64());
    let kept = memories(&app, "working", 2).await;
    assert_eq!(kept[1]["structured_data"], json!({"n": "2"}));
    let only = json!({"query": {"term": {"session_id": "s"}}});
    let request = format!("POST {API}/box/memories/working/_delete_by_query");
    assert_eq!(app.done(&request, only).await["deleted"], 2);
}

/// Two containers can keep their memories in the same indices, and each has only its own.
#[rstest]
#[tokio::test]
async fn containers_share_indices_but_no_memories(#[future(awt)] app: App) {
    make(&app, "box", json!({})).await;
    make(&app, "other", json!({})).await;
    let body = json!({"structured_data": {"n": 1}, "namespace": {"session_id": "s"}});
    let kept = app
        .done(&format!("POST {API}/other/memories"), body.clone())
        .await;
    let id = kept["working_memory_id"].as_str().expect("an id");
    memories(&app, "working", 0).await;
    memories(&app, "sessions", 0).await;
    let (status, answer) = app
        .call(&format!("GET {API}/box/memories/working/{id}"), None)
        .await;
    assert_eq!((status, reason(&answer)), (404, "Memory not found"));
    let began = app.seen(&format!("{API}/other/memories/sessions/s")).await;
    app.done(&format!("POST {API}/box/memories"), body).await;
    let still = app.seen(&format!("{API}/other/memories/sessions/s")).await;
    assert_eq!(began, still);
    let all = json!({"query": {"match_all": {}}});
    let request = format!("POST {API}/box/memories/working/_delete_by_query");
    assert_eq!(app.done(&request, all).await["deleted"], 1);
    let request = format!("DELETE {API}/box?delete_all_memories=true");
    let (status, answer) = app.call(&request, None).await;
    let why = "Cannot delete memory indices as multiple containers share the index prefix 'default'. Please delete the container without index deletion, or use delete_by_query API for data cleanup.";
    assert_eq!((status, reason(&answer)), (409, why));
}

#[rstest]
#[case::a_model_that_is_not_there(
    "POST", "/_create", json!({"name": "x", "configuration": {"llm_id": "no"}}), 400,
    "LLM model with ID no not found"
)]
#[case::a_model_for_vectors_that_is_not_there(
    "POST", "/_create",
    json!({"name": "x", "configuration": {"embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "no"}}),
    400, "Embedding model with ID no not found"
)]
#[case::the_id_of_another("POST", "/_create", json!({"name": "x", "memory_container_id": "box"}), 409,
    "memory container id 'box' already exists"
)]
#[case::a_prefix_that_is_no_name(
    "POST", "/_create", json!({"name": "x", "configuration": {"index_prefix": "a*"}}), 400,
    "missing or invalid index prefix [a*] must not contain the following characters"
)]
#[case::another_model_for_the_same_index(
    "POST", "/_create",
    json!({"name": "x", "configuration": {
        "index_prefix": "notes", "use_system_index": false, "llm_id": "thinker",
        "embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "m", "embedding_dimension": 4,
        "strategies": [{"type": "SEMANTIC", "namespace": ["user"]}],
    }}),
    400, "Cannot create memory container: Embedding configuration conflicts with existing shared index."
)]
#[case::nothing_to_add("POST", "/box/memories", json!(null), 400, "Add memory request has empty body")]
#[case::to_a_container_that_is_not_there(
    "POST", "/no/memories", json!({}), 404, "Memory container not found"
)]
#[case::no_such_memory("GET", "/box/memories/working/no", json!(null), 404, "Memory not found")]
#[case::no_such_kind(
    "GET", "/box/memories/zz/no", json!(null), 400,
    "Invalid memory type: zz. Must be one of: sessions, working, long-term, history"
)]
#[case::a_change_of_the_history(
    "PUT", "/box/memories/history/no", json!({"action": "x"}), 404, "Memory not found"
)]
#[case::no_query("POST", "/box/memories/working/_delete_by_query", json!({}), 400,
    "Validation Failed: 1: Query is required;"
)]
#[case::a_search_for_nothing(
    "POST", "/box/memories/long-term/_semantic_search", json!({}), 400,
    "query cannot be null or blank"
)]
#[case::an_unknown_parameter(
    "GET", "/box?x=1", json!(null), 400,
    "request [/_plugins/_ml/memory_containers/box] contains unrecognized parameter: [x]"
)]
#[case::a_word_for_yes(
    "DELETE", "/box?delete_all_memories=x", json!(null), 400,
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn a_request_that_cannot_be(
    #[future(awt)] learning: App,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] why: &str,
) {
    let body = Some(body).filter(|body| !body.is_null());
    let (found, answer) = learning.call(&format!("{method} {API}{path}"), body).await;
    assert_eq!(found, status, "{answer}");
    assert!(reason(&answer).starts_with(why), "{answer}");
}

#[rstest]
#[case::by_meaning("_semantic_search", "Semantic")]
#[case::by_meaning_and_words("_hybrid_search", "Hybrid")]
#[tokio::test]
async fn a_container_that_learns_nothing_has_no_facts_to_find(
    #[future(awt)] app: App,
    #[case] path: &str,
    #[case] name: &str,
) {
    make(&app, "box", json!({})).await;
    let request = format!("GET {API}/box/memories/long-term/{path}");
    let (status, answer) = app.call(&request, Some(json!({"query": "x"}))).await;
    let why = format!("This memory container does not have an embedding model configured. {name}");
    assert_eq!(status, 400);
    assert!(reason(&answer).starts_with(&why), "{answer}");
    let request = format!("GET {API}/box/memories/long-term/_search");
    let (status, answer) = app.call(&request, Some(json!({}))).await;
    let why = "Invalid memory type or memory type is disabled: long-term";
    assert_eq!((status, reason(&answer)), (400, why));
}

#[rstest]
#[tokio::test]
async fn a_cluster_can_go_without_the_memory_of_agents(#[future(awt)] app: App) {
    let off = json!({"transient": {"plugins.ml_commons.agentic_memory_enabled": false}});
    app.done("PUT /_cluster/settings", off).await;
    let (status, answer) = app.call(&format!("GET {API}/box"), None).await;
    let why = "The Agentic Memory APIs are not enabled. To enable, please update the setting plugins.ml_commons.agentic_memory_enabled";
    assert_eq!((status, reason(&answer)), (403, why));
}
