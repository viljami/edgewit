//! The memory of agents in a cluster (ADR 0353): every node knows the containers, and with security on a user gets only at the
//! own ones and at those for a role of theirs.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/_ml/memory_containers";

struct People {
    cluster: Cluster,
    /// The node that is asked.
    at: usize,
}

impl People {
    async fn ask(&mut self, user: &str, request: &str, body: &Value) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        self.cluster.auth = Some(secured::login(user));
        let body = Some(body.to_string()).filter(|body| body != "null");
        let path = format!("{API}{path}");
        self.cluster
            .call(self.at, method, &path, body.as_deref())
            .await
    }

    /// The answer to a request that works.
    async fn done(&mut self, user: &str, request: &str, body: &Value) -> Value {
        let (status, answer) = self.ask(user, request, body).await;
        assert_eq!(status, StatusCode::OK, "{user}: {request}: {answer}");
        answer
    }
}

async fn people() -> People {
    let cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let at = cluster.follower().await;
    let mut people = People { cluster, at };
    for user in ["kirk", "uhura"] {
        let container = json!({"name": "notes", "memory_container_id": user});
        people.done(user, "POST /_create", &container).await;
    }
    people
}

#[tokio::test(flavor = "multi_thread")]
async fn a_container_is_only_there_for_its_owner() {
    let mut people = people().await;
    let said = json!({"structured_data": {"n": 1}, "namespace": {"session_id": "s"}});
    let kept = people.done("kirk", "POST /kirk/memories", &said).await;
    let memory = kept["working_memory_id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let all = json!({"query": {"match_all": {}}});
    for at in 0..people.cluster.nodes.len() {
        people.at = at;
        let shown = people.done("kirk", "GET /kirk", &Value::Null).await;
        assert_eq!(shown["owner"]["name"], "kirk");
        for (user, expected) in [("kirk", vec!["kirk"]), ("admin", vec!["kirk", "uhura"])] {
            let found = people.done(user, "POST /_search", &all).await;
            assert_eq!(secured::ids(&found["hits"]["hits"]), expected);
        }
        let found = people
            .done("kirk", "POST /kirk/memories/working/_search", &all)
            .await;
        assert_eq!(found["hits"]["total"]["value"], 1);
    }
    // Nobody else gets at it, however they ask.
    let one = format!("/kirk/memories/working/{memory}");
    for (request, body) in [
        ("GET /kirk", Value::Null),
        ("PUT /kirk", json!({"name": "mine"})),
        ("DELETE /kirk?delete_all_memories=true", Value::Null),
        ("POST /kirk/memories", said.clone()),
        (&format!("GET {one}"), Value::Null),
        (&format!("PUT {one}"), json!({"structured_data": {}})),
        (&format!("DELETE {one}"), Value::Null),
        ("POST /kirk/memories/working/_search", all.clone()),
        ("POST /kirk/memories/working/_delete_by_query", all.clone()),
        (
            "POST /kirk/memories/long-term/_semantic_search",
            json!({"query": "x"}),
        ),
        (
            "POST /kirk/memories/long-term/_hybrid_search",
            json!({"query": "x"}),
        ),
    ] {
        let (status, answer) = people.ask("uhura", request, &body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{request}: {answer}");
        let reason = answer["error"]["reason"].as_str().unwrap_or_default();
        assert!(reason.ends_with("container"), "{answer}");
    }
    // Both containers have their memories in the same indices.
    let (status, _) = people
        .ask(
            "uhura",
            &format!("GET /uhura/memories/working/{memory}"),
            &Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The memories in a container for others, too, still have an owner each.
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_container_keeps_memories_apart() {
    let mut people = people().await;
    let shared = json!({"name": "crew", "memory_container_id": "crew", "backend_roles": ["admin"]});
    people.done("kirk", "POST /_create", &shared).await;
    let said = json!({"structured_data": {"n": 1}, "namespace": {"session_id": "s"}});
    let mut kept = Vec::new();
    for user in ["kirk", "admin"] {
        let answer = people.done(user, "POST /crew/memories", &said).await;
        kept.push(
            answer["working_memory_id"]
                .as_str()
                .expect("an id")
                .to_owned(),
        );
    }
    let all = json!({"query": {"match_all": {}}});
    let search = "POST /crew/memories/working/_search";
    let found = people.done("kirk", search, &all).await;
    assert_eq!(secured::ids(&found["hits"]["hits"]), kept[..1]);
    let of_admin = format!("GET /crew/memories/working/{}", kept[1]);
    let (status, answer) = people.ask("kirk", &of_admin, &Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // An aggregation could count what others said.
    let count = json!({"aggs": {"all": {"global": {}, "aggs": {"n": {"value_count": {"field": "infer"}}}}}});
    let (status, answer) = people.ask("kirk", search, &count).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let gone = "POST /crew/memories/working/_delete_by_query";
    assert_eq!(people.done("kirk", gone, &all).await["deleted"], 1);
    assert_eq!(
        people.done("admin", search, &all).await["hits"]["total"]["value"],
        1
    );
}

/// A container has models called for who adds to it, so only for who may call them.
#[tokio::test(flavor = "multi_thread")]
async fn a_container_calls_a_model_only_for_who_may() {
    let mut people = people().await;
    people.cluster.auth = Some(secured::login("admin"));
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": "https://localhost:1/",
            "request_body": "{}"}],
    }});
    let settings = json!({"persistent": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["https://localhost:1/.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    for (method, path, body) in [
        (Method::PUT, "/_cluster/settings", settings),
        (Method::POST, "/_plugins/_ml/models/_register", model),
    ] {
        let body = body.to_string();
        let (status, answer) = people
            .cluster
            .call(people.at, method, path, Some(&body))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let container =
        json!({"name": "a", "memory_container_id": "a", "configuration": {"llm_id": "m"}});
    people.done("kirk", "POST /_create", &container).await;
    let message = json!({"role": "user", "content": [{"type": "text", "text": "Hi"}]});
    let said = json!({"messages": [message]});
    let (status, answer) = people.ask("kirk", "POST /a/memories", &said).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let reason = answer["error"]["reason"].as_str().unwrap_or_default();
    let expected = "no permissions for [cluster:admin/opensearch/ml/predict]";
    assert!(reason.starts_with(expected), "{answer}");
}

/// The job of the cluster removes what ran out, whoever it belongs to; a dry run only looks at what its sender may use.
#[tokio::test(flavor = "multi_thread")]
async fn memories_run_out_for_everybody() {
    let mut people = people().await;
    let name = |name: &str| format!("plugins.ml_commons.memory.{name}");
    let on = json!({"persistent": {name("retention_enabled"): true, name("retention_job_throttle_seconds"): 1}});
    people.cluster.auth = Some(secured::login("admin"));
    let (status, answer) = people
        .cluster
        .call(
            people.at,
            Method::PUT,
            "/_cluster/settings",
            Some(&on.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let rules = json!({"configuration": {"retention_policy": {"sessions": {"max_count": 1}}}});
    for user in ["kirk", "uhura"] {
        people.done(user, &format!("PUT /{user}"), &rules).await;
        for session in ["a", "b"] {
            let said = json!({"structured_data": {"n": 1}, "namespace": {"session_id": format!("{user}-{session}")}});
            people
                .done(user, &format!("POST /{user}/memories"), &said)
                .await;
        }
    }
    for (user, expected) in [("uhura", vec!["uhura"]), ("admin", vec!["kirk", "uhura"])] {
        let all = people
            .done(user, "POST /_retention/_dry_run", &Value::Null)
            .await;
        let results = all["results"].as_array().expect("results");
        let ids: Vec<_> = results
            .iter()
            .map(|result| &result["container_id"])
            .collect();
        assert_eq!(ids, expected);
        for result in results {
            assert_eq!(result["total_would_delete"], 2, "{result}");
        }
    }
    let (status, _) = people
        .ask("uhura", "POST /kirk/_retention/_dry_run", &Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, answer) = people
        .ask("uhura", "POST /_retention/_execute", &Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        answer["error"]["reason"],
        "Only administrators (all_access) may trigger the memory retention job on demand."
    );
    // As if the last run had been long ago, for the manager, whichever node that is.
    let last = json!({"schedule": {"interval": {"start_time": 1}}}).to_string();
    people.cluster.auth = Some(secured::login("admin"));
    let path = "/.plugins-ml-jobs/_doc/MEMORY_RETENTION?refresh=true";
    let (status, answer) = people
        .cluster
        .call(people.at, Method::PUT, path, Some(&last))
        .await;
    assert!(status.is_success(), "{answer}");
    let all = json!({"query": {"match_all": {}}});
    for user in ["kirk", "uhura"] {
        let mut left = Vec::new();
        for _ in 0..300 {
            let search = format!("POST /{user}/memories/sessions/_search");
            let found = people.done(user, &search, &all).await;
            left = secured::ids(&found["hits"]["hits"]);
            if left.len() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(left, [format!("{user}-b")]);
    }
}
