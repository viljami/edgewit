//! `_plugins/_ml/memory_containers/{id}/memories/sessions`: conversations that begin before anything is said.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/agentic-memory-apis/create-session/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/memory_containers";

/// Makes a container that works as `more` says: its id, which its indices begin with.
async fn made(mut configuration: Value) -> String {
    let id = unique_name("sessions");
    configuration["index_prefix"] = json!(id);
    configuration["use_system_index"] = json!(false);
    let body = json!({"name": "a", "memory_container_id": id, "configuration": configuration});
    let path = format!("{API}/_create");
    ok("POST", &path, Some(&body.to_string())).await;
    id
}

async fn begin(container: &str, body: Option<&Value>) -> (u16, Value) {
    let path = format!("{API}/{container}/memories/sessions");
    let body = body.map(Value::to_string);
    let (status, answer) = call("POST", &path, body.as_deref()).await;
    (status.as_u16(), answer)
}

async fn remove(id: &str) {
    let path = format!("{API}/{id}?delete_all_memories=true");
    ok("DELETE", &path, None).await;
}

#[tokio::test]
async fn a_session_keeps_what_it_begins_with() {
    let id = made(json!({})).await;
    let mut kept = Map::new();
    for (name, body) in [
        ("nothing", json!({})),
        (
            "everything",
            json!({
                "session_id": "all", "summary": "sum", "metadata": {"a": {"b": 1}}, "namespace": {"user_id": "bob", "n": 1},
                "agents": {"x": 1}, "additional_info": {"z": [2]}, "owner_id": "me", "memory_container_id": "x",
                "nope": 1,
            }),
        ),
        ("a number", json!({"summary": 3})),
        ("no objects", json!({"metadata": "x", "namespace": "x"})),
        ("a blank id", json!({"session_id": " "})),
    ] {
        let (status, answer) = begin(&id, Some(&body)).await;
        assert_eq!(
            (status, &answer["status"]),
            (200, &json!("created")),
            "{answer}"
        );
        let session = answer["session_id"].as_str().expect("an id");
        let wanted = body["session_id"].as_str().map(str::trim);
        if let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) {
            assert_eq!(session, wanted);
        }
        let path = format!("{API}/{id}/memories/sessions/{session}");
        let mut session = ok("GET", &path, None).await;
        for time in ["created_time", "last_updated_time"] {
            assert!(session[time].is_i64(), "{session}");
            session[time] = json!("[time]");
        }
        assert_eq!(session["memory_container_id"], json!(id));
        session["memory_container_id"] = json!("[container]");
        kept.insert(name.to_owned(), session);
    }
    remove(&id).await;
    assert_json_snapshot!(Value::Object(kept));
}

#[tokio::test]
async fn a_session_that_exists_stays_as_it_is() {
    let id = made(json!({})).await;
    let first = json!({"session_id": "s", "summary": "first"});
    let again = json!({"session_id": "s", "summary": "again"});
    assert_eq!(
        begin(&id, Some(&first)).await,
        (200, json!({"session_id": "s", "status": "created"}))
    );
    assert_eq!(
        begin(&id, Some(&again)).await,
        (200, json!({"session_id": "s", "status": "exists"}))
    );
    let path = format!("{API}/{id}/memories/sessions/s");
    assert_eq!(ok("GET", &path, None).await["summary"], "first");
    remove(&id).await;
}

#[tokio::test]
async fn some_sessions_cannot_begin() {
    let (id, without) = (
        made(json!({})).await,
        made(json!({"disable_session": true})).await,
    );
    let mut refused = Map::new();
    for (case, container, body) in [
        ("no body", id.as_str(), None),
        ("no sessions", without.as_str(), Some(json!({}))),
        ("no container", "nope", Some(json!({}))),
    ] {
        let (status, answer) = begin(container, body.as_ref()).await;
        let error = &answer["error"];
        let error = json!([status, error["type"], error["reason"]]);
        refused.insert(case.to_owned(), error);
    }
    remove(&id).await;
    ok(
        "DELETE",
        &format!("{API}/{without}?delete_all_memories=true"),
        None,
    )
    .await;
    assert_json_snapshot!(Value::Object(refused));
}
