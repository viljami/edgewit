//! Memories that run out: the `retention_policy` of `_plugins/_ml/memory_containers`, `_retention/_dry_run` and
//! `_retention/_execute`. <https://docs.opensearch.org/3.10/ml-commons-plugin/agentic-memory/>
//!
//! All of it is one test, because the setting that turns it on is one for the whole cluster.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/memory_containers";
const ENABLED: &str = "plugins.ml_commons.memory.retention_enabled";

async fn done(method: &str, path: &str, body: &Value) -> Value {
    let body = Some(body.to_string()).filter(|body| body != "null");
    ok(method, path, body.as_deref()).await
}

async fn turn(on: Value) {
    let settings = json!({"persistent": {ENABLED: on}});
    done("PUT", "/_cluster/settings", &settings).await;
}

/// Waits until OpenSearch has scheduled the job that removes memories, which it does a moment after [`turn`]. Until then
/// a dry run of the container `id` warns that there is none.
async fn scheduled(id: &str) {
    let dry = format!("{API}/{id}/_retention/_dry_run");
    let mut report = Value::Null;
    for _ in 0..300 {
        report = done("POST", &dry, &Value::Null).await;
        if !report["warnings"].to_string().contains("no retention job") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no job after 30 seconds: {report}");
}

/// What each of `requests` is answered: the status with the error, or with the whole answer, and `id` as `ID`.
async fn answers(id: &str, requests: &[(&str, &str, Value)]) -> Map<String, Value> {
    let mut all = Map::new();
    for (case, request, body) in requests {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let path = format!("{API}{}", path.replace("ID", id));
        let body = Some(body.to_string()).filter(|body| body != "null");
        let (status, answer) = call(method, &path, body.as_deref()).await;
        let error = &answer["error"];
        let said = if error.is_object() {
            json!([error["type"], error["reason"]])
        } else {
            plain(&answer, id)
        };
        all.insert((*case).to_owned(), json!([status.as_u16(), said]));
    }
    all
}

/// `answer` without the times, and with `id` named.
fn plain(answer: &Value, id: &str) -> Value {
    let text = answer.to_string().replace(id, "ID");
    let mut plain: Value = serde_json::from_str(&text).expect("JSON");
    for time in ["created_time", "last_updated_time", "evaluated_at"] {
        if let Some(time) = plain.get_mut(time) {
            assert!(time.is_i64(), "{answer}");
            *time = json!("[time]");
        }
    }
    plain
}

/// The time `days` ago.
fn ago(days: u64) -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("now");
    (now.as_secs() - days * 24 * 60 * 60) * 1000
}

/// A model that nobody calls: its id.
async fn model() -> String {
    let body = json!({"name": unique_name("model"), "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "parameters": {}, "credential": {"key": "changeme"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/x", "request_body": "{}",
        }],
    }});
    let made = done("POST", "/_plugins/_ml/models/_register", &body).await;
    made["model_id"].as_str().expect("an id").to_owned()
}

/// Makes the container `id`, whose indices are the user's own and which works as `more` says.
async fn make(id: &str, more: Value) {
    let mut configuration = json!({"index_prefix": id, "use_system_index": false});
    let more = more.as_object().expect("fields").clone();
    configuration.as_object_mut().expect("fields").extend(more);
    let body = json!({"name": "a", "memory_container_id": id, "configuration": configuration});
    done("POST", &format!("{API}/_create"), &body).await;
}

async fn remove(id: &str) {
    let path = format!("{API}/{id}?delete_all_memories=true");
    done("DELETE", &path, &Value::Null).await;
}

/// Puts a memory with the id `name` in the index of its `kind`.
async fn put(id: &str, (kind, name): (&str, &str), mut memory: Value) {
    memory["memory_container_id"] = json!(id);
    let path = format!("/{id}-memory-{kind}/_doc/{name}?pipeline=_none&refresh=true");
    let (status, answer) = call("PUT", &path, Some(&memory.to_string())).await;
    assert_eq!(status, 201, "{answer}");
}

/// The ids of all memories in the container `id`.
async fn left(id: &str) -> Vec<String> {
    done("POST", &format!("/{id}-memory-*/_refresh"), &Value::Null).await;
    let all = json!({"size": 100, "_source": false});
    let found = done("POST", &format!("/{id}-memory-*/_search"), &all).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let ids = hits.iter().map(|hit| hit["_id"].as_str().expect("an id"));
    let mut ids: Vec<_> = ids.map(str::to_owned).collect();
    ids.sort();
    ids
}

/// Without the setting nothing runs out.
async fn off(id: &str) {
    let session = json!({
        "messages": [{"role": "user", "content": [{"type": "text", "text": "x"}]}],
        "namespace": {"session_id": "s"},
    });
    done("POST", &format!("{API}/{id}/memories"), &session).await;
    let rules = json!({"retention_policy": {"sessions": {"max_count": 1}}});
    let wrong = json!({"retention_policy": {"sessions": {"max_count": 0}}});
    let refused = answers(
        id,
        &[
            (
                "a new container",
                "POST /_create",
                json!({"name": "a", "configuration": rules}),
            ),
            ("rules", "PUT /ID", json!({"configuration": rules})),
            (
                "rules for nobody",
                "PUT /nope",
                json!({"configuration": rules}),
            ),
            (
                "rules that cannot be",
                "PUT /ID",
                json!({"configuration": wrong}),
            ),
            (
                "pinned",
                "PUT /ID/memories/sessions/s",
                json!({"pinned": true}),
            ),
            ("what would go", "POST /ID/_retention/_dry_run", json!(null)),
            ("a run", "POST /_retention/_execute", json!(null)),
        ],
    )
    .await;
    assert_json_snapshot!("while_all_memories_stay", refused);
    let none = json!({"configuration": {"retention_policy": null}});
    done("PUT", &format!("{API}/{id}"), &none).await;
}

/// Rules are kept, changed and refused.
async fn rules(id: &str) {
    let set = |policy: Value| json!({"configuration": {"retention_policy": policy}});
    let all = answers(
        id,
        &[
            ("none by choice", "GET /ID", json!(null)),
            ("what would go then", "POST /ID/_retention/_dry_run", json!({})),
            (
                "a rule",
                "PUT /ID",
                set(json!({"sessions": {"retention_days": 3, "max_count": "4"}})),
            ),
            (
                "another kind",
                "PUT /ID",
                set(json!({"HISTORY": {"max_count": 5}, "long-term": {}})),
            ),
            ("nothing", "PUT /ID", set(json!({}))),
            (
                "a limit less",
                "PUT /ID",
                set(json!({"sessions": {"max_count": null}})),
            ),
            ("all of it", "GET /ID", json!(null)),
            (
                "another memory",
                "PUT /ID",
                set(json!({"zz": {"max_count": 5}})),
            ),
            (
                "what was said",
                "PUT /ID",
                set(json!({"working": {"max_count": 5}})),
            ),
            (
                "days of history",
                "PUT /ID",
                set(json!({"history": {"retention_days": 5}})),
            ),
            (
                "no days",
                "PUT /ID",
                set(json!({"sessions": {"retention_days": 0}})),
            ),
            (
                "pinned words",
                "PUT /ID/memories/working/nope",
                json!({"pinned": true}),
            ),
            (
                "new words that are pinned",
                "POST /ID/memories",
                json!({"pinned": true, "messages": [{"role": "user", "content": [{"type": "text", "text": "x"}]}]}),
            ),
            (
                "a run with a body",
                "POST /_retention/_execute",
                json!({"container_id": "x"}),
            ),
            ("no such container", "POST /nope/_retention/_dry_run", json!(null)),
        ],
    )
    .await;
    let mut all = Value::from(all);
    for case in ["a rule", "another kind", "nothing", "a limit less"] {
        assert_eq!(all[case][1]["result"], "updated", "{case}");
        all[case] = json!("[updated]");
    }
    assert_json_snapshot!("rules", all);
}

/// Fills the container `id` with memories of different ages.
async fn fill(id: &str) {
    for (name, days) in [
        ("old", 30),
        ("pinned", 40),
        ("a", 4),
        ("b", 3),
        ("c", 2),
        ("d", 1),
    ] {
        put(
            id,
            ("sessions", name),
            json!({"last_updated_time": ago(days), "created_time": 1}),
        )
        .await;
    }
    let pin = format!("{API}/{id}/memories/sessions/pinned");
    done("PUT", &pin, &json!({"pinned": true})).await;
    let shown = done("GET", &pin, &Value::Null).await;
    assert_eq!(shown["pinned"], true, "{shown}");
    for (name, days, more) in [
        ("w-old-1", 1, json!({"session_id": "old"})),
        ("w-old-2", 1, json!({"namespace": {"session_id": "old"}})),
        ("w-pinned", 40, json!({"session_id": "pinned"})),
        (
            "w-a",
            4,
            json!({"session_id": "a", "namespace": {"session_id": "a"}}),
        ),
        ("w-d", 40, json!({"session_id": "d"})),
        ("w-lost", 20, json!({"session_id": "lost"})),
        ("w-lost-lately", 1, json!({"session_id": "lost"})),
        ("w-nobody", 20, json!({"messages": []})),
        ("w-somebody", 20, json!({"namespace": {"user_id": "u"}})),
    ] {
        let mut words = more;
        words["created_time"] = json!(ago(days));
        put(id, ("working", name), words).await;
    }
    for (name, days, pinned) in [
        ("f-old", 30, false),
        ("f-pinned", 40, true),
        ("f-a", 3, false),
        ("f-b", 2, false),
        ("f-c", 1, false),
    ] {
        let fact = json!({"memory": "x", "last_updated_time": ago(days), "pinned": pinned});
        put(id, ("long-term", name), fact).await;
    }
    for (name, days) in [("h-a", 3), ("h-b", 2), ("h-c", 1)] {
        put(id, ("history", name), json!({"created_time": ago(days)})).await;
    }
}

#[tokio::test]
async fn memories_run_out() {
    turn(json!(null)).await;
    let id = unique_name("retention");
    make(&id, json!({})).await;
    off(&id).await;
    turn(json!(true)).await;
    scheduled(&id).await;
    rules(&id).await;
    remove(&id).await;

    let (id, model) = (unique_name("retention"), model().await);
    let learns = json!({
        "llm_id": model, "embedding_model_id": model, "embedding_model_type": "TEXT_EMBEDDING",
        "embedding_dimension": 2, "strategies": [{"type": "SEMANTIC", "namespace": ["user_id"]}],
        "retention_policy": {
            "sessions": {"retention_days": 10, "max_count": 2},
            "long-term": {"retention_days": 10, "max_count": 2}, "history": {"max_count": 1},
        },
    });
    make(&id, learns).await;
    fill(&id).await;
    let dry = format!("{API}/{id}/_retention/_dry_run");
    let first = done("POST", &dry, &Value::Null).await;
    // As if a first run had been here long ago.
    let seen = json!({"doc": {"orphan_sweep_baseline_time": ago(100)}});
    let container = format!("/.plugins-ml-am-memory-container/_update/{id}?refresh=true");
    done("POST", &container, &seen).await;
    let later = done("POST", &dry, &Value::Null).await;
    assert_eq!(later["total_would_delete"], 12, "{later}");
    let all = done("POST", &format!("{API}/_retention/_dry_run"), &Value::Null).await;
    let results = all["results"].as_array().expect("results");
    let same = results
        .iter()
        .find(|result| result["container_id"] == json!(id));
    let same = same.expect("the container among all");
    assert_eq!(same["would_delete"], later["would_delete"]);
    let reports = json!({"first": plain(&first, &id), "later": plain(&later, &id)});
    assert_json_snapshot!("what_would_go", reports);

    let stay = [
        "c",
        "d",
        "f-b",
        "f-c",
        "f-pinned",
        "h-c",
        "pinned",
        "w-d",
        "w-lost-lately",
        "w-pinned",
        "w-somebody",
    ];
    let run = done("POST", &format!("{API}/_retention/_execute"), &Value::Null).await;
    assert_eq!(run["triggered"], true, "{run}");
    assert_json_snapshot!("a_run", run);
    let mut still = Vec::new();
    for _ in 0..900 {
        still = left(&id).await;
        if still == stay {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(still, stay);
    remove(&id).await;
    turn(json!(null)).await;
    let model = format!("/_plugins/_ml/models/{model}");
    call("DELETE", &model, None).await;
}
