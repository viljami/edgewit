//! Scripts in a cluster: any node takes a stored one, and the next search on every node uses it (ADR 0220); a Painless one
//! runs where the document is, and its result reaches the copies (ADR 0486).

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, REPLICATED};

#[tokio::test(flavor = "multi_thread")]
async fn every_node_searches_with_a_script_from_any_node() {
    let cluster = Cluster::start().await;
    let (coordinator, follower) = (cluster.node("c1"), cluster.follower().await);
    let call = async |at, method, path: &str, body: &str| {
        let (status, answer) = cluster.call(at, method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    call(coordinator, Method::PUT, "/logs", REPLICATED).await;
    for n in 0..6 {
        let path = format!("/logs/_doc/{n}?refresh=true");
        let body = json!({"n": n}).to_string();
        call(coordinator, Method::PUT, &path, &body).await;
    }

    for (at, op, expected) in [(follower, "gte", 4), (coordinator, "lt", 2)] {
        let source = json!({"query": {"range": {"n": {op: "{{n}}"}}}});
        let script = json!({"script": {"lang": "mustache", "source": source}}).to_string();
        call(at, Method::PUT, "/_scripts/from", &script).await;
        for at in 0..cluster.nodes.len() {
            let body = r#"{"id": "from", "params": {"n": 2}}"#;
            let answer = call(at, Method::POST, "/logs/_search/template", body).await;
            assert_eq!(answer["hits"]["total"]["value"], expected, "{at}: {answer}");
            let shown = cluster.get(at, "/_scripts/from").await;
            assert_eq!(shown["script"]["source"], source.to_string());
        }
    }

    call(follower, Method::DELETE, "/_scripts/from", "").await;
    for at in 0..cluster.nodes.len() {
        let (status, _) = cluster.call(at, Method::GET, "/_scripts/from", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{at}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_painless_script_changes_documents_from_any_node() {
    let cluster = Cluster::start().await;
    cluster.logs(REPLICATED).await;
    let (coordinator, follower) = (cluster.node("c1"), cluster.follower().await);
    let call = async |at, method, path: &str, body: &str| {
        let (status, answer) = cluster.call(at, method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    let adds = r#"{"script": {"lang": "painless", "source": "ctx._source.n += params.by"}}"#;
    call(coordinator, Method::PUT, "/_scripts/adds/update", adds).await;

    // Each document is on one of three shards, and each request comes to one of four nodes.
    for id in 0..10 {
        let at = id % cluster.nodes.len();
        let body = r#"{"script": {"id": "adds", "params": {"by": 100}}}"#;
        call(at, Method::POST, &format!("/logs/_update/{id}"), body).await;
    }
    let lines: String = (0..10)
        .map(|id| {
            let action = json!({"update": {"_id": id.to_string()}});
            let script = json!({"script": format!("ctx._source.fresh{} = ctx._source.n", id % 2)});
            [action, script]
                .map(|line| line.to_string() + "\n")
                .concat()
        })
        .collect();
    let bulk = call(follower, Method::POST, "/logs/_bulk?refresh=true", &lines).await;
    assert_eq!(bulk["errors"], false, "{bulk}");
    let body = r#"{"query": {"range": {"fresh1": {"gte": 0}}}, "script": "ctx.op = ctx._source.n > 105 ? 'delete' : 'noop'"}"#;
    let path = "/logs/_update_by_query?refresh=true";
    let changed = call(follower, Method::POST, path, body).await;
    let counted = ["total", "updated", "deleted", "noops"].map(|name| changed[name].clone());

    assert_eq!(counted, [5, 0, 2, 3], "{changed}");

    let body = r#"{"source": {"index": "logs"}, "dest": {"index": "copy"}, "script": {"source": "ctx._id = 'x' + ctx._id; if (ctx._source.n == 100) { ctx.op = 'noop' }"}}"#;
    let copied = call(follower, Method::POST, "/_reindex?refresh=true", body).await;
    let counted = ["total", "created", "noops"].map(|name| copied[name].clone());
    assert_eq!(counted, [8, 7, 1], "{copied}");
    let found = cluster.get(coordinator, "/copy/_search?q=_id:x2").await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}

/// What the shards found is put together on the node that was asked, which looks up the stored scripts for that.
#[tokio::test(flavor = "multi_thread")]
async fn every_node_aggregates_with_a_stored_script() {
    let cluster = Cluster::start().await;
    cluster.logs(REPLICATED).await;
    let coordinator = cluster.node("c1");
    let scripts = [
        (
            "add",
            "state.n = (state.n == null ? 0L : state.n) + doc['n'].value",
        ),
        ("join", "long all = 0; for (s in states) { all += s } all"),
        ("double", "params.count * 2"),
        ("some", "params.count > 0"),
        ("last", "values.length == 0 ? 0 : values[values.length - 1]"),
        ("rare", "1.0 / params._superset_freq.longValue()"),
    ];
    for (name, source) in scripts {
        let body = json!({"script": {"lang": "painless", "source": source}}).to_string();
        let path = format!("/_scripts/{name}");
        let (status, answer) = cluster
            .call(coordinator, Method::PUT, &path, Some(&body))
            .await;
        assert!(status.is_success(), "{answer}");
    }
    let search = json!({"size": 0, "aggs": {
        "scripted": {"scripted_metric": {
            "map_script": {"id": "add"}, "combine_script": "state.n == null ? 0L : state.n", "reduce_script": {"id": "join"},
        }},
        "each": {"histogram": {"field": "n", "interval": 5}, "aggs": {
            "twice": {"bucket_script": {"buckets_path": {"count": "_count"}, "script": {"id": "double"}}},
            "kept": {"bucket_selector": {"buckets_path": {"count": "_count"}, "script": {"id": "some"}}},
            "before": {"moving_fn": {"buckets_path": "_count", "window": 2, "script": {"id": "last"}}},
            "newest": {"top_hits": {"size": 1}},
        }},
        "few": {"filter": {"term": {"n": 3}}, "aggs": {
            "rare": {"significant_terms": {"field": "n", "min_doc_count": 1, "script_heuristic": {"script": {"id": "rare"}}}},
        }},
    }})
    .to_string();

    for at in 0..cluster.nodes.len() {
        let (_, answer) = cluster
            .call(at, Method::POST, "/logs/_search", Some(&search))
            .await;
        let found = &answer["aggregations"];
        assert_eq!(found["scripted"]["value"], 45, "{at}: {answer}");
        let buckets = found["each"]["buckets"].as_array().unwrap();
        let shown: Vec<_> = buckets
            .iter()
            .map(|bucket| [&bucket["twice"]["value"], &bucket["before"]["value"]])
            .collect();
        assert_eq!(shown, [[10.0, 0.0], [10.0, 5.0]], "{at}: {answer}");
        let rare = &found["few"]["rare"]["buckets"][0];
        assert_eq!([&rare["key"], &rare["score"]], [3.0, 1.0], "{at}: {answer}");
    }
}

/// A bucket that is foretold has the key after the last one, also when the pipelines wait for `top_hits`.
#[rstest::rstest]
#[case::reduced(json!({}))]
#[case::waiting_for_hits(json!({"newest": {"top_hits": {"size": 1}}}))]
#[tokio::test(flavor = "multi_thread")]
async fn every_node_foretells_buckets(#[case] mut subs: serde_json::Value) {
    let cluster = Cluster::start().await;
    cluster.logs(REPLICATED).await;
    subs["next"] = json!({"moving_avg": {"buckets_path": "_count", "predict": 1}});
    let histogram = json!({"field": "n", "interval": 5, "keyed": true});
    let search = json!({"size": 0, "aggs": {"each": {"histogram": histogram, "aggs": subs}}});

    for at in 0..cluster.nodes.len() {
        let (_, answer) = cluster
            .call(at, Method::POST, "/logs/_search", Some(&search.to_string()))
            .await;
        let foretold = &answer["aggregations"]["each"]["buckets"]["10.0"];
        assert_eq!(
            foretold,
            &json!({"key": 10.0, "doc_count": 0, "next": {"value": 5.0}}),
            "{at}: {answer}"
        );
    }
}
