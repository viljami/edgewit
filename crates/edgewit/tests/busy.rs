//! Admission control (ADR 0450) on a node whose limits are zero, so that it is always too busy: what its clients hear, what it
//! lets through and what it counts. The answers are those of OpenSearch 3.10.1. What a node uses is that of the process, so
//! everything is in one test.

mod common;

use common::{AppServer, server};
use serde_json::{Value, json};

/// Sets the mode, with limits of zero and windows of one look.
async fn put(server: &AppServer, mode: &str) {
    let settings = json!({"transient": {
        "admission_control": {
            "transport.mode": mode,
            "transport.io_usage.mode_override": "disabled",
            "search.cpu_usage.limit": 0,
            "indexing.cpu_usage.limit": 0,
        },
        "node.resource.tracker": {
            "global_cpu_usage.window_duration": "500ms",
            "global_jvmmp.window_duration": "500ms",
        },
    }});
    let set = server.put("/_cluster/settings").json(&settings).await;
    set.assert_status_ok();
}

/// The section `name` of the node's statistics.
async fn stats(server: &AppServer, name: &str) -> Value {
    let stats: Value = server.get(&format!("/_nodes/stats/{name}")).await.json();
    let nodes = stats["nodes"].as_object().expect("nodes");
    let node = nodes.values().next().expect("a node");
    node[name].clone()
}

fn reason(action: &str, kind: &str) -> String {
    format!(
        "CPU usage admission controller rejected the request for action [{action}] as CPU limit reached for action-type \
         [{kind}]"
    )
}

async fn call(server: &AppServer, method: &str, path: &str, body: &str) -> Value {
    let kind = if path.contains("_bulk") || path.contains("_msearch") {
        "application/x-ndjson"
    } else {
        "application/json"
    };
    let request = server.method(method.parse().expect("a method"), path);
    let answer = request.content_type(kind).bytes(body.to_owned().into());
    let answer = answer.await;
    let status = answer.status_code().as_u16();
    json!({"status": status, "body": answer.json::<Value>()})
}

/// Searches that begin now, of any kind.
const SEARCHES: [(&str, &str, &str); 6] = [
    ("POST", "/a/_search", "{}"),
    ("POST", "/a/_count", "{}"),
    ("POST", "/a/_search?scroll=1m", "{}"),
    ("POST", "/_plugins/_sql", r#"{"query": "SELECT n FROM a"}"#),
    ("POST", "/_plugins/_ppl", r#"{"query": "source=a"}"#),
    (
        "POST",
        "/a/_delete_by_query",
        r#"{"query": {"match_all": {}}}"#,
    ),
];

/// What goes on, and what is no search and no write of a document.
const OTHERS: [(&str, &str, &str); 7] = [
    ("GET", "/a/_doc/1", ""),
    (
        "GET",
        "/_mget",
        r#"{"docs": [{"_index": "a", "_id": "1"}]}"#,
    ),
    ("GET", "/a/_explain/1", r#"{"query": {"match_all": {}}}"#),
    ("GET", "/a", ""),
    ("GET", "/_cluster/health", ""),
    ("POST", "/a/_refresh", ""),
    ("POST", "/a/_search/point_in_time?keep_alive=1m", ""),
];

#[tokio::test]
async fn a_busy_node_refuses_new_searches_and_writes() {
    let server = server();
    server
        .put("/a/_doc/1?refresh=true")
        .json(&json!({"n": 1}))
        .await;
    server
        .put("/a/_doc/2?refresh=true")
        .json(&json!({"n": 2}))
        .await;
    let scroll = call(&server, "POST", "/a/_search?scroll=1m&size=1", "{}").await;
    let point = call(
        &server,
        "POST",
        "/a/_search/point_in_time?keep_alive=1m",
        "",
    )
    .await;
    assert_eq!(stats(&server, "resource_usage_stats").await, json!({}));

    tokio::spawn(edgewit::workload::busy::watch(".".into()));
    put(&server, "enforced").await;
    while stats(&server, "resource_usage_stats").await == json!({}) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let search = reason("indices:data/read/search[phase/query]", "SEARCH");
    for (method, path, body) in SEARCHES {
        let answer = call(&server, method, path, body).await;
        assert_eq!(answer["status"], 429, "{path}: {answer}");
        assert!(answer.to_string().contains(&search), "{path}: {answer}");
    }
    let found = &call(&server, "POST", "/a/_search", "{}").await["body"]["error"];
    let cause = json!([{"type": "rejected_execution_exception", "reason": search}]);
    assert_eq!(found["type"], "search_phase_execution_exception");
    assert_eq!(found["reason"], "all shards failed");
    assert_eq!(found["root_cause"], cause);
    let several = call(&server, "POST", "/a/_msearch", "{}\n{}\n").await;
    assert_eq!(several["status"], 200);
    assert_eq!(several["body"]["responses"][0]["status"], 429);
    let point = json!({"pit": {"id": point["body"]["pit_id"]}}).to_string();
    let pinned = call(&server, "POST", "/_search", &point).await;
    assert_eq!(pinned["status"], 429, "{pinned}");

    let write = reason("indices:data/write/bulk[s][p]", "INDEXING");
    let refused = json!({"type": "rejected_execution_exception", "reason": write});
    for (method, path, body) in [
        ("PUT", "/a/_doc/3", r#"{"m": 3}"#),
        ("DELETE", "/a/_doc/1", ""),
        ("POST", "/a/_update/1", r#"{"doc": {"m": 2}}"#),
    ] {
        let answer = call(&server, method, path, body).await;
        let mut error = refused.clone();
        error["root_cause"] = json!([refused]);
        let expected = json!({"status": 429, "body": {"error": error, "status": 429}});
        assert_eq!(answer, expected, "{method} {path}");
    }
    let lines = "{\"index\":{\"_id\":\"3\"}}\n{\"b\":3}\n{\"delete\":{\"_id\":\"1\"}}\n";
    let bulk = call(&server, "POST", "/a/_bulk", lines).await;
    let item = |id: &str| json!({"_index": "a", "_id": id, "status": 429, "error": refused});
    assert_eq!(bulk["body"]["errors"], true);
    let items = json!([{"index": item("3")}, {"delete": item("1")}]);
    assert_eq!(bulk["body"]["items"], items);

    for (method, path, body) in OTHERS {
        let answer = call(&server, method, path, body).await;
        assert_eq!(answer["status"], 200, "{path}: {answer}");
    }
    let next = json!({"scroll_id": scroll["body"]["_scroll_id"], "scroll": "1m"}).to_string();
    let next = call(&server, "POST", "/_search/scroll", &next).await;
    assert_eq!(next["body"]["hits"]["hits"][0]["_id"], "2", "{next}");
    let mapping = call(&server, "GET", "/a/_mapping", "").await;
    let properties = &mapping["body"]["a"]["mappings"]["properties"];
    assert_eq!(
        properties["m"],
        Value::Null,
        "a refused document adds no field"
    );

    let counted = stats(&server, "admission_control").await;
    let counts = json!({"search": 9, "indexing": 4});
    let expected = json!({
        "global_cpu_usage": {"transport": {"rejection_count": counts}},
        "global_io_usage": {"transport": {"rejection_count": {}}},
    });
    assert_eq!(counted, expected);

    put(&server, "monitor_only").await;
    // The windows are the same, so the node still knows its use.
    let search = call(&server, "POST", "/a/_search", "{}").await;
    assert_eq!(search["body"]["hits"]["total"]["value"], 2);
    let write = call(&server, "PUT", "/a/_doc/3", r#"{"m": 3}"#).await;
    assert_eq!(write["status"], 201);
    let counted = stats(&server, "admission_control").await;
    let counts = json!({"search": 10, "indexing": 5});
    assert_eq!(
        counted["global_cpu_usage"]["transport"]["rejection_count"],
        counts
    );
}
