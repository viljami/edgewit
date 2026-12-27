//! SQL and PPL in a cluster (ADR 0235): a statement reads the shards of every node through any node, and a cursor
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

/// How many documents `many_logs` has: `n` counts them from 0.
const MANY: i64 = 2_500;

async fn many_logs() -> Cluster {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(LOGS).await;
    let more: Vec<String> = (10..MANY)
        .map(|n| format!("{{\"index\":{{\"_index\":\"logs\"}}}}\n{{\"n\":{n},\"tag\":\"t\"}}\n"))
        .collect();
    let bulk = "/_bulk?refresh=true";
    let (status, answer) = cluster
        .call(coordinator, Method::POST, bulk, Some(&more.concat()))
        .await;
    assert_eq!((status, &answer["errors"]), (StatusCode::OK, &json!(false)));
    cluster
}

/// Groups by an expression are counted from every shard once, by the index or from the hits, and leave no scroll.
#[tokio::test(flavor = "multi_thread")]
async fn groups_by_expressions_count_all_shards() {
    let cluster = many_logs().await;
    for at in 0..cluster.nodes.len() {
        for (path, query, expected) in [
            // By the index: one bucket for each tag.
            (
                "_sql",
                "SELECT length(tag) l, count(*), max(n) FROM logs GROUP BY l",
                json!([[1, 2_490, 2_499], [2, 10, 9]]),
            ),
            // From the hits.
            (
                "_sql",
                "SELECT n % 2, count(*), sum(n * 2), count(DISTINCT n % 100) FROM logs GROUP BY n % 2",
                json!([[0, 1_250, 3_122_500, 50], [1, 1_250, 3_125_000, 50]]),
            ),
            (
                "_sql",
                "SELECT upper(tag), count(*) FROM logs WHERE n % 1000 = 999 GROUP BY upper(tag)",
                json!([["T", 2]]),
            ),
            (
                "_ppl",
                "source=logs | stats count() by span(n, 1000)",
                json!([[1_000, 0], [1_000, 1_000], [500, 2_000]]),
            ),
        ] {
            let found = rows(&cluster, at, path, query).await;
            assert_eq!(found, expected, "{query}");
        }

        let all = "/_search/scroll/_all";
        let (_, freed) = cluster.call(at, Method::DELETE, all, None).await;
        assert_eq!(freed["num_freed"], 0, "{freed}");
    }
    // The key of the documents without a value crosses the nodes too.
    let path = "/logs/_doc?refresh=true";
    let (status, _) = cluster
        .call(0, Method::POST, path, Some("{\"n\": 1}"))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    for at in 0..cluster.nodes.len() {
        let tags = "SELECT tag, count(*) FROM logs GROUP BY tag";
        assert_eq!(
            rows(&cluster, at, "_sql", tags).await,
            json!([[null, 1], ["t", 2_490], ["t0", 4], ["t1", 3], ["t2", 3]])
        );
    }
}

/// Each table of a join and each subquery is read from the shards of every node, and leaves no scroll.
#[tokio::test(flavor = "multi_thread")]
async fn joins_and_subqueries_read_all_shards() {
    let cluster = many_logs().await;
    for at in 0..cluster.nodes.len() {
        for (query, expected) in [
            (
                "SELECT count(*), sum(a.n) FROM logs a JOIN logs b ON a.n = b.n + 1",
                json!([[2_499, 3_123_750]]),
            ),
            (
                "SELECT a.n, b.tag FROM logs a LEFT JOIN logs b ON b.n = a.n + 2495 WHERE a.n < 6 ORDER BY a.n DESC LIMIT 3",
                json!([[5, null], [4, "t"], [3, "t"]]),
            ),
            (
                "SELECT t.tag, max(b.n) FROM (SELECT tag, max(n) AS m FROM logs GROUP BY tag) AS t JOIN logs b ON b.n = t.m - 1 GROUP BY t.tag",
                json!([["t", 2_498], ["t0", 8], ["t1", 6], ["t2", 7]]),
            ),
            (
                "SELECT n FROM logs WHERE n > (SELECT avg(n) FROM logs) AND n IN (SELECT n * 1000 FROM logs) ORDER BY n",
                json!([[2_000]]),
            ),
        ] {
            let found = rows(&cluster, at, "_sql", query).await;
            assert_eq!(found, expected, "{query}");
        }

        let all = "/_search/scroll/_all";
        let (_, freed) = cluster.call(at, Method::DELETE, all, None).await;
        assert_eq!(freed["num_freed"], 0, "{freed}");
    }
}

/// A condition or an order that takes more than an index has goes through the hits of every shard, and leaves no scroll.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_computed_goes_through_the_hits_of_all_shards() {
    let cluster = many_logs().await;
    for at in 0..cluster.nodes.len() {
        let rarest = "SELECT n FROM logs WHERE n % 1000 = 999 ORDER BY abs(n - 2000), n";
        assert_eq!(
            rows(&cluster, at, "_sql", rarest).await,
            json!([[1999], [999]])
        );

        let every = "SELECT n FROM logs WHERE n % 2 = 1 ORDER BY n";
        let odd: Vec<Value> = (1..MANY).step_by(2).map(|n| json!([n])).collect();
        assert_eq!(rows(&cluster, at, "_sql", every).await, json!(odd));

        let first = "SELECT n FROM logs WHERE n % 2 = 1 ORDER BY n LIMIT 2 OFFSET 600";
        assert_eq!(
            rows(&cluster, at, "_sql", first).await,
            json!([[1201], [1203]])
        );

        let piped = "source=logs | where n % 1000 = 999 | sort - n | fields n";
        assert_eq!(
            rows(&cluster, at, "_ppl", piped).await,
            json!([[1999], [999]])
        );

        for (query, expected) in [
            (
                "source=logs | dedup n | stats count(), max(n)",
                json!([[MANY, MANY - 1]]),
            ),
            (
                "source=logs | where n < 2 | fields n | lookup logs n replace tag | sort n",
                json!([[0, "t0"], [1, "t1"]]),
            ),
        ] {
            assert_eq!(rows(&cluster, at, "_ppl", query).await, expected, "{query}");
        }

        let failed = json!({"query": "SELECT n FROM logs WHERE date(concat('x', tag)) > now()"});
        let (status, answer) = ask(&cluster, at, "_sql", failed).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");

        let all = "/_search/scroll/_all";
        let (_, freed) = cluster.call(at, Method::DELETE, all, None).await;
        assert_eq!(freed["num_freed"], 0, "{freed}");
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
        // What a role hides cannot be found through an expression either, and rows it hides stay out.
        let computed = "SELECT _id FROM people WHERE length(owner) > 0 ORDER BY upper(owner)";
        let found = rows(&cluster, at, "_sql", computed).await;
        assert_eq!(found.as_array().map(Vec::len), Some(3), "{found}");
        let probe = json!({"query": "SELECT _id FROM people WHERE length(ssn) > 0"});
        let (status, answer) = ask(&cluster, at, "_sql", probe).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        for query in [
            "SELECT count(*) FROM people GROUP BY length(ssn)",
            "SELECT max(length(ssn)) FROM people",
        ] {
            let (status, answer) = ask(&cluster, at, "_sql", json!({"query": query})).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {answer}");
        }
        // The mask of a note has 64 letters and digits, and is in the group, never the note.
        for query in [
            "SELECT note, count(*) FROM people GROUP BY note",
            "SELECT upper(note), count(*) FROM people GROUP BY upper(note)",
        ] {
            let groups = rows(&cluster, at, "_sql", query).await;
            let groups = groups.as_array().expect("rows");
            assert_eq!(groups.len(), 3, "{query}: {groups:?}");
            for group in groups {
                assert_eq!(group[0].as_str().map(str::len), Some(64), "{group}");
                assert_eq!(group[1], 1, "{group}");
            }
        }
        let grouped = "SELECT length(owner), count(*), sum(length(owner)) FROM people GROUP BY 1";
        assert_eq!(
            rows(&cluster, at, "_sql", grouped).await,
            json!([[4, 3, 12]])
        );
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
    }
}
