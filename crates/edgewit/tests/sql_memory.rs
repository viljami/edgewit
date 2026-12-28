//! What a statement of SQL or PPL keeps on the node counts towards `indices.breaker.request.limit` (ADR 0330). The limit is
//! the node's, so this file runs alone in its own process, and its tests look at one statement after another.

mod common;

use axum::http::StatusCode;
use axum_test::TestServer;
use common::server;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

/// How many documents there are, each with a `k` of its own.
const MANY: usize = 6_000;

/// What searches keep is counted for the whole process, so one test runs at a time.
static TURN: Mutex<()> = Mutex::const_new(());

async fn alone() -> (MutexGuard<'static, ()>, common::AppServer) {
    (TURN.lock().await, server())
}

async fn limit(server: &TestServer, limit: Value) {
    server
        .put("/_cluster/settings")
        .json(&json!({"transient": {"indices.breaker.request.limit": limit}}))
        .await
        .assert_status_ok();
}

async fn ask(server: &TestServer, path: &str, query: &str) -> (StatusCode, Value) {
    let answer = server
        .post(&format!("/_plugins/{path}"))
        .json(&json!({"query": query}))
        .await;
    (answer.status_code(), answer.json())
}

/// The bytes that the running searches keep.
async fn used(server: &TestServer) -> Value {
    let stats = server.get("/_nodes/stats/breaker").await.json::<Value>();
    let nodes = stats["nodes"].as_object();
    nodes
        .and_then(|nodes| nodes.values().next())
        .map(|node| node["breakers"]["request"]["estimated_size_in_bytes"].clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_statement_that_would_keep_too_much_is_refused_and_the_node_goes_on() {
    let (_turn, server) = alone().await;
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"k": {"type": "keyword"}, "g": {"type": "keyword"}, "n": {"type": "long"}}}}))
        .await
        .assert_status_ok();
    let long = "x".repeat(200);
    let mut lines = String::new();
    for n in 0..MANY {
        lines.push_str("{\"index\":{}}\n");
        lines.push_str(
            &json!({"k": format!("{long}{n}"), "g": format!("g{}", n % 3), "n": n}).to_string(),
        );
        lines.push('\n');
    }
    server
        .post("/logs/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(lines.into())
        .await
        .assert_status_ok();

    // A page of a thousand buckets or hits fits, six thousand groups do not.
    limit(&server, json!("3500kb")).await;
    for (path, query) in [
        // Counted by the index: with the groups so far, a next page has no room.
        ("_sql", "SELECT k, count(*) FROM logs GROUP BY k LIMIT 1"),
        ("_sql", "SELECT DISTINCT k FROM logs LIMIT 1"),
        ("_ppl", "source=logs | stats count() by k | head 1"),
        // Counted from the hits.
        (
            "_sql",
            "SELECT count(*) FROM logs GROUP BY concat(k, cast(n AS string)) LIMIT 1",
        ),
        // One group that keeps many values.
        ("_sql", "SELECT count(DISTINCT concat(k, k)) FROM logs"),
        ("_ppl", "source=logs | stats values(k) by g"),
        // The rows of a table that joins, the pairs that match, and the rows of a subquery.
        (
            "_sql",
            "SELECT a.n FROM logs a JOIN logs b ON a.k = b.k LIMIT 1",
        ),
        (
            "_sql",
            "SELECT count(*) FROM logs a JOIN logs b ON a.g = b.g",
        ),
        (
            "_sql",
            "SELECT count(*) FROM (SELECT concat(k, k) FROM logs LIMIT 20000) AS t",
        ),
        // All rows, those of another search, and the pairs.
        ("_ppl", "source=logs | dedup k | head 1"),
        ("_ppl", "source=logs | where n < 9 | join n logs | head 1"),
        (
            "_ppl",
            "source=logs | fields n | append [source=logs] | stats count()",
        ),
        (
            "_ppl",
            "source=logs | fields g | join left=l right=r on l.g = r.g [source=logs | fields g] | stats count()",
        ),
        // The values of a subquery, which fit while it runs, and the statement around it.
        (
            "_sql",
            "SELECT count(DISTINCT k) FROM logs WHERE k IN (SELECT k FROM logs WHERE n < 4000)",
        ),
    ] {
        let (status, answer) = ask(&server, path, query).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{query}: {answer}");
        let details = answer["error"]["details"].as_str().unwrap_or_default();
        assert!(details.contains("Data too large"), "{query}: {answer}");
        assert_eq!(used(&server).await, 0, "{query}");
    }

    // What keeps little still runs.
    let few = "SELECT g, count(*), max(n) FROM logs GROUP BY concat(g, ''), g";
    let (status, answer) = ask(&server, "_sql", few).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["total"], 3);
    for (query, expected) in [
        (
            "SELECT a.n FROM logs a JOIN logs b ON a.n = b.n WHERE b.n < 2",
            json!([[0], [1]]),
        ),
        // More rows than an answer has, for the statement around them.
        (
            "SELECT count(*), max(n) FROM (SELECT a.n FROM logs a JOIN logs b ON b.n < 2) AS t",
            json!([[2 * MANY, MANY - 1]]),
        ),
        (
            "SELECT count(*) FROM (SELECT n FROM logs LIMIT 20000) AS t",
            json!([[MANY]]),
        ),
    ] {
        let (status, answer) = ask(&server, "_sql", query).await;
        assert_eq!(status, StatusCode::OK, "{query}: {answer}");
        assert_eq!(answer["datarows"], expected, "{query}");
        assert_eq!(used(&server).await, 0, "{query}");
    }

    let few = "source=logs | where n < 2000 | fields n | join left=l right=r on l.n = r.n [source=logs | where n < 2 | fields n] | fields n";
    let (status, answer) = ask(&server, "_ppl", few).await;
    assert_eq!(
        (status, &answer["datarows"]),
        (StatusCode::OK, &json!([[0], [1]])),
        "{answer}"
    );
    assert_eq!(used(&server).await, 0);

    // With room, all of them come.
    limit(&server, Value::Null).await;
    let (status, answer) = ask(&server, "_sql", "SELECT k FROM logs GROUP BY k").await;
    assert_eq!((status, &answer["total"]), (StatusCode::OK, &json!(MANY)));
    assert_eq!(used(&server).await, 0);
}

#[tokio::test]
async fn what_functions_make_of_a_short_text_counts() {
    let (_turn, server) = alone().await;
    server
        .put("/notes/_doc/1?refresh=true")
        .json(&json!({"k": "x".repeat(200)}))
        .await
        .assert_status(StatusCode::CREATED);
    limit(&server, json!("3500kb")).await;

    let doubled = ["r = concat(r, r)"; 16].join(", ");
    let nested = (0..16).fold("k".to_owned(), |text, _| {
        format!("replace({text}, 'x', 'xx')")
    });
    for eval in [
        // Values that stay, one after the other.
        format!("r = concat(k, k), {doubled}"),
        // Values on the way to one, which itself is short.
        format!("r = length({nested})"),
        "r = array_length(transform(split(k, ''), x -> mvjoin(transform(split(k, ''), y -> k), '')))".to_owned(),
        "r = length(reduce(split(k, ''), k, (acc, x) -> concat(acc, acc)))".to_owned(),
    ] {
        let query = format!("source=notes | eval {eval} | fields k");
        let (status, answer) = ask(&server, "_ppl", &query).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{eval}: {answer}");
        assert_eq!(used(&server).await, 0, "{eval}");
    }

    let few = "source=notes | eval r = length(reduce(split('abc', ''), 'x', (acc, x) -> concat(acc, acc))) | fields r";
    let (status, answer) = ask(&server, "_ppl", few).await;
    assert_eq!(
        (status, &answer["datarows"]),
        (StatusCode::OK, &json!([[8]]))
    );
}

/// A `timewrap` of few rows can have a column for each.
#[tokio::test]
async fn the_cells_of_a_wide_answer_count() {
    let (_turn, server) = alone().await;
    // Each an hour and a second after the one before.
    let times: Vec<String> = (0..2_000).map(|n| (n * 3_601).to_string()).collect();
    let query = format!(
        "makeresults format=csv data='t:long\n{}' | eval t = from_unixtime(t) | eval n = 1 | timewrap 1h",
        times.join("\n")
    );
    limit(&server, json!("20mb")).await;

    let (status, answer) = ask(&server, "_ppl", &query).await;

    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{answer}");
    assert_eq!(used(&server).await, 0);
}

/// One document in the list of every row that leads to it.
#[tokio::test]
async fn documents_that_many_rows_lead_to_count_for_each() {
    let (_turn, server) = alone().await;
    server
        .put("/parts/_doc/1?refresh=true")
        .json(&json!({"k": "a", "next": "b", "text": "x".repeat(20_000)}))
        .await
        .assert_status(StatusCode::CREATED);
    limit(&server, json!("5mb")).await;

    for (rows, expected) in [(2, StatusCode::OK), (1_000, StatusCode::TOO_MANY_REQUESTS)] {
        let query = format!(
            "makeresults count={rows} | eval s = 'a' \
             | graphlookup parts start=s edge=next-->k as r | fields r"
        );
        let (status, answer) = ask(&server, "_ppl", &query).await;
        assert_eq!(status, expected, "{answer}");
        assert_eq!(used(&server).await, 0);
    }
}
