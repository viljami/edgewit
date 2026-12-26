//! `_plugins/_ml/memory_containers`, the memory of agents, for all that works without a model.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/agentic-memory/>

use std::time::Duration;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/memory_containers";

async fn done(request: &str, body: &Value) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let body = Some(body.to_string()).filter(|body| body != "null");
    ok(method, &format!("{API}{path}"), body.as_deref()).await
}

/// Makes a container with indices of its own: its id.
async fn made() -> String {
    let id = unique_name("memories");
    let body = json!({
        "name": "a", "description": "d", "memory_container_id": id,
        "configuration": {
            "index_prefix": id, "use_system_index": false, "parameters": {"p": 1},
            "index_settings": {"working_memory_index": {"index": {"number_of_shards": "1"}}},
        },
    });
    let made = done("POST /_create", &body).await;
    assert_eq!(
        made,
        json!({"memory_container_id": id, "status": "created"})
    );
    id
}

async fn remove(id: &str) {
    let gone = done(
        &format!("DELETE /{id}?delete_all_memories=true"),
        &Value::Null,
    )
    .await;
    assert_eq!(gone["result"], "deleted");
}

/// `shown` without the times, and with `id` named.
fn plain(shown: &Value, id: &str) -> Value {
    let text = shown.to_string().replace(id, "[container]");
    let mut plain: Value = serde_json::from_str(&text).expect("JSON");
    for time in ["created_time", "last_updated_time"] {
        assert!(plain[time].is_i64(), "{time}: {plain}");
        plain[time] = json!("[time]");
    }
    plain
}

#[tokio::test]
async fn a_container_is_kept() {
    let id = made().await;
    let shown = done(&format!("GET /{id}"), &Value::Null).await;
    assert_json_snapshot!("a_container", plain(&shown, &id));
    let change =
        json!({"name": "b", "backend_roles": ["x"], "configuration": {"max_infer_size": 3}});
    let changed = done(&format!("PUT /{id}"), &change).await;
    assert_eq!(changed["result"], "updated");
    let shown = done(&format!("GET /{id}"), &Value::Null).await;
    assert_json_snapshot!("a_changed_container", plain(&shown, &id));
    // OpenSearch lets a search find a change only with the next refresh.
    let search = json!({"query": {"bool": {"must": {"match": {"name": "b"}}, "filter": {"ids": {"values": [id]}}}}});
    let mut found = json!(null);
    for _ in 0..100 {
        found = done("POST /_search", &search).await["hits"]["hits"].take();
        if found[0].is_object() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(found[0]["_id"], json!(id));
    remove(&id).await;
    let (status, answer) = call("GET", &format!("{API}/{id}"), None).await;
    let why =
        format!("Failed to find memory container with the provided memory container id: {id}");
    assert_eq!(
        (status.as_u16(), &answer["error"]["reason"]),
        (404, &json!(why))
    );
}

#[tokio::test]
async fn what_is_added_is_kept() {
    let id = made().await;
    let message = json!({"role": "user", "content": [{"type": "text", "text": "I like tea"}]});
    let body = json!({
        "messages": [message], "message_id": 4, "namespace": {"user_id": "bob", "session_id": "s"},
        "tags": {"topic": "t"}, "metadata": {"status": "x"}, "checkpoint_id": "c",
    });
    let kept = done(&format!("POST /{id}/memories"), &body).await;
    assert_eq!(kept["session_id"], "s");
    let memory = kept["working_memory_id"].as_str().expect("an id");
    let one = format!("/{id}/memories/working/{memory}");
    let shown = done(&format!("GET {one}"), &Value::Null).await;
    assert_json_snapshot!("what_was_said", plain(&shown, &id));
    let session = format!("/{id}/memories/sessions/s");
    let shown = done(&format!("GET {session}"), &Value::Null).await;
    assert_json_snapshot!("a_conversation", plain(&shown, &id));

    let change = json!({"structured_data": {"k": 1}, "tags": {"t": "2"}, "infer": true});
    done(&format!("PUT {one}"), &change).await;
    let change = json!({"summary": "tea", "agents": {"a": "1"}, "namespace": {}});
    done(&format!("PUT {session}"), &change).await;
    let shown = done(&format!("GET {one}"), &Value::Null).await;
    assert_json_snapshot!("a_changed_memory", plain(&shown, &id));
    let shown = done(&format!("GET {session}"), &Value::Null).await;
    assert_json_snapshot!("a_changed_conversation", plain(&shown, &id));
    let gone = done(&format!("DELETE {one}"), &Value::Null).await;
    assert_eq!(gone["result"], "deleted");
    remove(&id).await;
}

#[tokio::test]
async fn data_is_kept_searched_and_removed() {
    let id = made().await;
    let add = format!("POST /{id}/memories");
    for n in [1, 2, 3] {
        let body = json!({
            "payload_type": "data", "structured_data": {"n": n}, "structured_data_blob": {"b": [n]},
            "binary_data": "AQID", "namespace": {"user_id": if n == 3 { "eve" } else { "bob" }},
        });
        let kept = done(&add, &body).await;
        assert!(kept.get("session_id").is_none(), "{kept}");
    }
    let base = format!("/{id}/memories/working");
    let of_bob = json!({"query": {"term": {"namespace.user_id": "bob"}}, "sort": ["created_time"]});
    let found = done(&format!("POST {base}/_search"), &of_bob).await;
    assert_eq!(found["hits"]["total"]["value"], 2);
    let hit = &found["hits"]["hits"][0]["_source"];
    assert_json_snapshot!("data", plain(hit, &id));
    let only = json!({"query": {"term": {"namespace.user_id": "bob"}}});
    let gone = done(&format!("POST {base}/_delete_by_query"), &only).await;
    assert_eq!(gone["deleted"], 2);
    let all = json!({"query": {"match_all": {}}});
    let found = done(&format!("GET {base}/_search"), &all).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    remove(&id).await;
}

#[tokio::test]
async fn requests_are_refused() {
    let id = made().await;
    let mut refused = Map::new();
    for (case, request, body) in [
        ("no name", "POST /_create", json!({})),
        (
            "no embedding model",
            "POST /_create",
            json!({"name": "a", "configuration": {"embedding_model_type": "REMOTE"}}),
        ),
        (
            "no dimension",
            "POST /_create",
            json!({"name": "a", "configuration": {"embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "x"}}),
        ),
        (
            "too many facts",
            "POST /_create",
            json!({"name": "a", "configuration": {"max_infer_size": 11}}),
        ),
        (
            "strategies without models",
            "POST /_create",
            json!({"name": "a", "configuration": {"strategies": [{"type": "SEMANTIC", "namespace": ["u"]}]}}),
        ),
        (
            "another strategy",
            "POST /_create",
            json!({"name": "a", "configuration": {"strategies": [{"type": "ZZ"}]}}),
        ),
        (
            "a model that is not there",
            "POST /_create",
            json!({"name": "a", "configuration": {"llm_id": "nope"}}),
        ),
        (
            "a role of two words",
            "POST /_create",
            json!({"name": "a", "backend_roles": ["a b"]}),
        ),
        (
            "memories that run out",
            "POST /_create",
            json!({"name": "a", "configuration": {"retention_policy": {"sessions": {"retention_days": 1}}}}),
        ),
        (
            "nothing to learn from",
            "POST /ID/memories",
            json!({"infer": true}),
        ),
        (
            "no model to learn with",
            "POST /ID/memories",
            json!({"infer": true, "messages": [{"role": "user", "content": [{"type": "text", "text": "x"}]}], "namespace": {"u": "b"}}),
        ),
        (
            "another type of memory",
            "POST /ID/memories",
            json!({"payload_type": "zz"}),
        ),
        (
            "no such memory",
            "GET /ID/memories/working/nope",
            json!(null),
        ),
        ("no such kind", "GET /ID/memories/zz/nope", json!(null)),
        (
            "no query",
            "POST /ID/memories/working/_delete_by_query",
            json!({}),
        ),
        (
            "no embedding",
            "POST /ID/memories/long-term/_semantic_search",
            json!({"query": "x"}),
        ),
        (
            "no embedding for both",
            "POST /ID/memories/long-term/_hybrid_search",
            json!({"query": "x"}),
        ),
        (
            "a blank query",
            "POST /ID/memories/long-term/_semantic_search",
            json!({"query": " "}),
        ),
    ] {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let path = format!("{API}{}", path.replace("ID", &id));
        let body = Some(body.to_string()).filter(|body| body != "null");
        let (status, answer) = call(method, &path, body.as_deref()).await;
        let (kind, reason) = (&answer["error"]["type"], &answer["error"]["reason"]);
        let why = json!([status.as_u16(), kind, reason]);
        refused.insert(case.to_owned(), why);
    }
    remove(&id).await;
    assert_json_snapshot!("refused_requests", refused);
}
