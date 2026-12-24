//! SQL and PPL in a cluster (ADR 0232): a statement reads the shards of every node through any node, and a cursor
//! goes on through any node too.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{
    Cluster, LOGS,
    secured::{login, people, secured},
};

/// The answer to `body` at `/_plugins/{path}` of node `at`.
async fn ask(cluster: &Cluster, at: usize, path: &str, body: Value) -> (StatusCode, Value) {
    let path = format!("/_plugins/{path}");
    cluster
        .call(at, Method::POST, &path, Some(&body.to_string()))
        .await
}

/// The rows of `query` in the language `path` on node `at`.
async fn rows(cluster: &Cluster, at: usize, path: &str, query: &str) -> Value {
    let (status, answer) = ask(cluster, at, path, json!({"query": query})).await;
    assert_eq!(status, StatusCode::OK, "{query}: {answer}");
    answer["datarows"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_answers_a_statement_from_all_shards() {
    let cluster = Cluster::start().await;
    cluster.logs(LOGS).await;
    for at in 0..cluster.nodes.len() {
        let sorted = "SELECT _id, n * 2 FROM logs WHERE n > 2 ORDER BY n DESC LIMIT 3";
        let found = rows(&cluster, at, "_sql", sorted).await;
        assert_eq!(found, json!([["9", 18], ["8", 16], ["7", 14]]));

        let grouped = "SELECT tag, count(*), sum(n) FROM logs GROUP BY tag HAVING count(*) > 3";
        assert_eq!(
            rows(&cluster, at, "_sql", grouped).await,
            json!([["t0", 4, 18]])
        );

        let tables = rows(&cluster, at, "_sql", "SHOW TABLES LIKE lo%").await;
        assert_eq!(tables[0][2], "logs", "{tables}");

        let piped = "source=logs | where n > 0 | stats sum(n) as s by tag | sort - s | head 2";
        assert_eq!(
            rows(&cluster, at, "_ppl", piped).await,
            json!([[18, "t0"], [15, "t2"]])
        );

        for path in ["_sql", "_ppl"] {
            let missing = match path {
                "_sql" => "SELECT n FROM nope",
                _ => "source=nope",
            };
            let (status, answer) = ask(&cluster, at, path, json!({"query": missing})).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
            assert_eq!(answer["error"]["type"], "IndexNotFoundException");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_goes_on_through_any_node_until_its_node_is_gone() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let query = json!({"query": "SELECT n FROM logs ORDER BY n", "fetch_size": 4});
    let (status, first) = ask(&cluster, coordinator, "_sql", query.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");

    let mut seen = vec![first["datarows"].clone()];
    let mut cursor = first["cursor"].clone();
    for name in ["n1", "n2"] {
        let at = cluster.node(name);
        let (status, page) = ask(&cluster, at, "_sql", json!({"cursor": cursor})).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        seen.push(page["datarows"].clone());
        cursor = page["cursor"].clone();
    }
    assert_eq!(
        json!(seen),
        json!([[[0], [1], [2], [3]], [[4], [5], [6], [7]], [[8], [9]]])
    );
    assert_eq!(cursor, Value::Null);

    // Closed through one node, it is gone for another.
    let (_, first) = ask(&cluster, coordinator, "_sql", query.clone()).await;
    let cursor = json!({"cursor": first["cursor"]});
    let closed = ask(&cluster, cluster.node("n1"), "_sql/close", cursor.clone()).await;
    assert_eq!(closed, (StatusCode::OK, json!({"succeeded": true})));
    let (status, answer) = ask(&cluster, cluster.node("n2"), "_sql", cursor).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(answer["error"]["type"], "SearchPhaseExecutionException");

    let (_, first) = ask(&cluster, coordinator, "_sql", query).await;
    let cursor = json!({"cursor": first["cursor"]});
    let other = cluster.node("n1");
    cluster.stop(coordinator).await;
    cluster.wait_for_nodes(other, 3).await;
    let (status, answer) = ask(&cluster, other, "_sql", cursor.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(answer["error"]["type"], "SearchPhaseExecutionException");
    let closed = ask(&cluster, other, "_sql/close", cursor).await;
    assert_eq!(closed, (StatusCode::OK, json!({"succeeded": true})));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_user_selects_only_what_the_roles_leave() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    cluster.auth = Some(login("kirk"));

    for at in 0..cluster.nodes.len() {
        let mine = "SELECT _id FROM people ORDER BY owner";
        let mut found = rows(&cluster, at, "_sql", mine).await;
        found
            .as_array_mut()
            .expect("rows")
            .sort_by_key(ToString::to_string);
        assert_eq!(found, json!([["1"], ["3"], ["5"]]));
        let counted = "source=people | stats count() by owner";
        assert_eq!(
            rows(&cluster, at, "_ppl", counted).await,
            json!([[3, "kirk"]])
        );

        let (status, hidden) = ask(
            &cluster,
            at,
            "_sql",
            json!({"query": "SELECT ssn FROM people"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{hidden}");
        let (status, masked) = ask(
            &cluster,
            at,
            "_sql",
            json!({"query": "SELECT count(*) FROM people GROUP BY note"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{masked}");
    }
}
