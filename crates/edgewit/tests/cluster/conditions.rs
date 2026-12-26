//! `if_seq_no` and `if_primary_term` in a cluster: the term is the shard's real primary term, which grows when another
//! copy takes over, so a condition read from the old primary never matches a write of the new one.

use std::fmt::Write;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const INDEX: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}}}"#;

/// The node holding the started primary of `logs`.
async fn primary(cluster: &Cluster, at: usize) -> Option<String> {
    let shards = cluster.get(at, "/_cat/shards/logs?format=json").await;
    let row = shards
        .as_array()?
        .iter()
        .find(|row| row["prirep"] == "p" && row["state"] == "STARTED")?;
    row["node"].as_str().map(str::to_owned)
}

async fn put(cluster: &Cluster, at: usize, seq_no: &Value, term: &Value) -> (StatusCode, Value) {
    let path = format!("/logs/_doc/1?if_seq_no={seq_no}&if_primary_term={term}");
    cluster
        .call(at, Method::PUT, &path, Some(r#"{"n":100}"#))
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_condition_from_before_a_failover_does_not_match_after_it() {
    let mut cluster = Cluster::start().await;
    let at = cluster.logs(INDEX).await;
    let before = cluster.get(at, "/logs/_doc/1").await;
    let (seq_no, old_term) = (&before["_seq_no"], &before["_primary_term"]);

    let old = primary(&cluster, at).await.expect("a primary");
    cluster.stop(cluster.node(&old)).await;
    cluster
        .wait(at, "/_cat/shards/logs?format=json", |rows| {
            rows.as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["prirep"] == "p" && row["state"] == "STARTED" && row["node"] != old.as_str()
                })
            })
        })
        .await;

    let after = cluster.get(at, "/logs/_doc/1").await;
    let term = &after["_primary_term"];
    assert_eq!(&after["_seq_no"], seq_no);
    assert!(term.as_u64() > old_term.as_u64(), "{before} then {after}");

    let search = r#"{"query":{"ids":{"values":["1"]}},"seq_no_primary_term":true}"#;
    let (_, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(search))
        .await;
    let hit = &found["hits"]["hits"][0];
    assert_eq!((&hit["_seq_no"], &hit["_primary_term"]), (seq_no, term));

    let (status, refused) = put(&cluster, at, seq_no, old_term).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        format!(
            "[1]: version conflict, required seqNo [{seq_no}], primary term [{old_term}]. current document has \
             seqNo [{seq_no}] and primary term [{term}]"
        )
    );

    let bulk = format!(
        "{}\n{{\"n\":101}}\n",
        json!({"index": {"_index": "logs", "_id": "1", "if_seq_no": seq_no, "if_primary_term": old_term}})
    );
    let (_, items) = cluster.call(at, Method::POST, "/_bulk", Some(&bulk)).await;
    assert_eq!(items["items"][0]["index"]["status"], 409, "{items}");

    let (status, written) = put(&cluster, at, seq_no, term).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(&written["_primary_term"], term);
}

const SHARDS: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1}}"#;

/// The versions of another system go with a write to the node of its shard, whichever node takes it, and to the replica.
#[tokio::test(flavor = "multi_thread")]
async fn versions_of_another_system_hold_on_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(SHARDS).await;
    let put = async |at: usize, id: usize, version: u64| {
        let path = format!("/logs/_doc/v{id}?version={version}&version_type=external");
        let body = format!(r#"{{"n":{version}}}"#);
        cluster.call(at, Method::PUT, &path, Some(&body)).await
    };
    for id in 0..6 {
        let (status, written) = put(id % 3, id, 7).await;
        assert_eq!(
            (status, &written["_version"]),
            (StatusCode::CREATED, &json!(7))
        );
        let (status, late) = put((id + 1) % 3, id, 7).await;
        assert_eq!(status, StatusCode::CONFLICT, "{late}");
    }

    let mut lines = String::new();
    for id in 0..6 {
        let version = if id % 2 == 0 { 8 } else { 6 };
        let action = json!({"index": {"_index": "logs", "_id": format!("v{id}"), "version": version, "version_type": "external"}});
        let creates =
            json!({"index": {"_index": "logs", "_id": format!("v{id}"), "op_type": "create"}});
        let alias =
            json!({"index": {"_index": "none", "_id": format!("v{id}"), "require_alias": true}});
        for action in [action, creates, alias] {
            writeln!(lines, "{action}\n{{\"n\":{version}}}").unwrap();
        }
    }
    let (_, answer) = cluster.call(at, Method::POST, "/_bulk", Some(&lines)).await;
    let items = answer["items"].as_array().unwrap().iter();
    let found: Vec<(&str, u64)> = items
        .map(|item| item.as_object().unwrap().iter().next().unwrap())
        .map(|(action, item)| (action.as_str(), item["status"].as_u64().unwrap()))
        .collect();
    let newer = [("index", 200), ("create", 409), ("index", 404)];
    let late = [("index", 409), ("create", 409), ("index", 404)];
    assert_eq!(
        found,
        [newer, late, newer, late, newer, late].concat(),
        "{answer}"
    );
    let (status, _) = cluster.call(at, Method::GET, "/none", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for at in 0..3 {
        let (status, late) = cluster
            .call(
                at,
                Method::DELETE,
                "/logs/_doc/v0?version=8&version_type=external",
                None,
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{late}");
        let read = cluster.get(at, "/logs/_doc/v0").await;
        assert_eq!(
            (&read["_version"], &read["_source"]),
            (&json!(8), &json!({"n": 8}))
        );
    }

    // An id that Edgewit picks goes to its shard, also through an alias that must be one.
    let aliased = r#"{"actions":[{"add":{"index":"logs","alias":"all"}}]}"#;
    cluster
        .call(at, Method::POST, "/_aliases", Some(aliased))
        .await;
    for n in 0..6 {
        let (status, written) = cluster
            .call(
                n % 3,
                Method::POST,
                "/all/_doc?require_alias=true",
                Some("{}"),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
        let path = format!("/logs/_doc/{}", written["_id"].as_str().unwrap());
        assert_eq!(cluster.get(at, &path).await["found"], true);
    }
    for path in [
        "/none/_doc?require_alias=true",
        "/none/_update/1?require_alias=true",
    ] {
        let body = r#"{"doc":{"n":1},"doc_as_upsert":true}"#;
        let (status, refused) = cluster.call(at, Method::POST, path, Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    }
    let (status, _) = cluster.call(at, Method::GET, "/none", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
