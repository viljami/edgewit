//! Data streams in a cluster (ADR 0130): any node takes the write that creates one, and every node reads it.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, SETTLE};

const TEMPLATE: &str = r#"{"index_patterns":["logs-*"],"data_stream":{},"template":{
    "settings":{"number_of_shards":3,"number_of_replicas":1}}}"#;
const DOCUMENT: &str = r#"{"@timestamp":1}"#;

const ADOPT: HeaderName = HeaderName::from_static("x-edgewit-adopt");

async fn ok(cluster: &Cluster, at: usize, method: Method, path: &str, body: Option<&str>) -> Value {
    let (status, answer) = cluster.call(at, method.clone(), path, body).await;
    assert!(status.is_success(), "{method} {path}: {status} {answer}");
    answer
}

fn repository(dir: &Path) -> Vec<(String, String)> {
    let path = dir.join("repo").to_string_lossy().into_owned();
    vec![("EDGEWIT_PATH__REPO".to_owned(), path)]
}

/// The names and generations of the streams node `at` knows.
async fn streams(cluster: &Cluster, at: usize) -> Vec<(String, u64)> {
    let answer = cluster.get(at, "/_data_stream").await;
    let streams = answer["data_streams"].as_array().expect("streams");
    streams
        .iter()
        .map(|stream| {
            let name = stream["name"].as_str().expect("a name").to_owned();
            (name, stream["generation"].as_u64().expect("a generation"))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_write_on_any_node_creates_the_stream() {
    let cluster = Cluster::start_with(repository).await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;

    for at in 0..cluster.nodes.len() {
        let stream = format!("logs-{at}");
        let backing = format!(".ds-{stream}-000001");
        // The first two arrive before the stream exists, at once.
        let auto = format!("/{stream}/_doc");
        let named = format!("/{stream}/_create/1");
        let (first, second) = tokio::join!(
            ok(&cluster, at, Method::POST, &auto, Some(DOCUMENT)),
            ok(&cluster, at, Method::PUT, &named, Some(DOCUMENT)),
        );
        assert_eq!(
            (&first["_index"], &second["_index"]),
            (&json!(backing), &json!(backing))
        );

        let action = json!({"create": {"_index": stream}});
        let lines = format!("{action}\n{DOCUMENT}\n").repeat(9)
            + &format!(
                "{}\n{DOCUMENT}\n",
                json!({"index": {"_index": stream, "_id": "2"}})
            );
        let answer = ok(&cluster, at, Method::POST, "/_bulk", Some(&lines)).await;
        let items = answer["items"].as_array().expect("items");
        assert!(
            items[..9]
                .iter()
                .all(|item| item["create"]["_index"] == backing.as_str()),
            "{answer}"
        );
        assert_eq!(items[9]["index"]["status"], 400, "{answer}");

        let (status, answer) = cluster
            .call(
                at,
                Method::PUT,
                &format!("/{stream}/_doc/1"),
                Some(DOCUMENT),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(
            answer["error"]["reason"],
            "only write ops with an op_type of create are allowed in data streams"
        );
        ok(
            &cluster,
            at,
            Method::POST,
            &format!("/{stream}/_refresh"),
            None,
        )
        .await;
        for reader in 0..cluster.nodes.len() {
            for name in [&stream, &backing] {
                let count = cluster.get(reader, &format!("/{name}/_count")).await;
                assert_eq!(count["count"], 11, "{name} on {reader}: {count}");
            }
        }
        let shown = cluster
            .get(at, &format!("/_data_stream/{stream}/_stats"))
            .await;
        assert_eq!(shown["data_streams"][0]["maximum_timestamp"], 1, "{shown}");
    }

    restored(&cluster).await;

    for at in 0..cluster.nodes.len() {
        ok(
            &cluster,
            at,
            Method::DELETE,
            &format!("/_data_stream/logs-{at}"),
            None,
        )
        .await;
        let (status, _) = cluster
            .call(at, Method::GET, &format!("/.ds-logs-{at}-000001"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

/// A restore through a node that is not the manager makes a stream again, which every node knows.
async fn restored(cluster: &Cluster) {
    let manager = cluster.manager(0).await;
    let at = (0..cluster.nodes.len())
        .find(|at| cluster.nodes[*at].name != manager)
        .expect("a node that is not the manager");
    let location = r#"{"type":"fs","settings":{"location":"b"}}"#;
    ok(cluster, at, Method::PUT, "/_snapshot/b", Some(location)).await;
    let taken = "/_snapshot/b/s?wait_for_completion=true";
    ok(
        cluster,
        at,
        Method::PUT,
        taken,
        Some(r#"{"indices":"logs-0"}"#),
    )
    .await;
    let rename = r#"{"rename_pattern":"logs-0","rename_replacement":"logs-copy"}"#;
    let restore = "/_snapshot/b/s/_restore?wait_for_completion=true";
    ok(cluster, at, Method::POST, restore, Some(rename)).await;

    let copy = ("logs-copy".to_owned(), 1);
    for reader in 0..cluster.nodes.len() {
        assert!(
            streams(cluster, reader).await.contains(&copy),
            "node {reader}"
        );
    }
    let count = cluster.get(at, "/logs-copy/_count").await;
    assert_eq!(count["count"], 11, "{count}");
    ok(cluster, at, Method::DELETE, "/_data_stream/logs-copy", None).await;
}

/// The header with which nodes restore a stream does nothing in a client's request.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_cannot_make_a_stream_of_an_index() {
    let cluster = Cluster::start().await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;
    ok(&cluster, 0, Method::PUT, "/.ds-mine-000001", None).await;
    let adopted = r#"{"backing":{"stream":"mine","timestamp_field":"@timestamp"},"indices":[".ds-mine-000001"]}"#;

    for at in 0..cluster.nodes.len() {
        let reply = cluster
            .client
            .send(
                &cluster.nodes[at].http.to_string(),
                Method::PUT,
                "/_data_stream/mine",
                &HeaderMap::from_iter([(ADOPT, HeaderValue::from_static("true"))]),
                adopted.into(),
                SETTLE,
            )
            .await
            .expect("an answer");
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    assert!(streams(&cluster, 0).await.is_empty());
}

/// What a writer knows of one acknowledged document: its id, its index, and the generation it had to be in or after.
type Acknowledged = (String, String, u64);

/// Writes documents through node `at` until `rolling` is over, half of them in bulk.
async fn write_until_done(cluster: &Cluster, at: usize, rolling: &AtomicU64) -> Vec<Acknowledged> {
    let mut written = Vec::new();
    for n in 0.. {
        let generation = rolling.load(Ordering::SeqCst);
        if generation > ROLLOVERS {
            break;
        }
        let id = format!("{at}-{n}");
        let index = if n % 2 == 0 {
            let path = format!("/logs-roll/_create/{id}");
            ok(cluster, at, Method::PUT, &path, Some(DOCUMENT)).await["_index"].clone()
        } else {
            let action = json!({"create": {"_index": "logs-roll", "_id": id}});
            let lines = format!("{action}\n{DOCUMENT}\n");
            let answer = ok(cluster, at, Method::POST, "/_bulk", Some(&lines)).await;
            let item = &answer["items"][0]["create"];
            assert_eq!(item["status"], 201, "{answer}");
            item["_index"].clone()
        };
        let index = index.as_str().expect("an index").to_owned();
        written.push((id, index, generation));
    }
    written
}

/// Every document of the stream with its index, each there once.
async fn stored(cluster: &Cluster, at: usize) -> BTreeMap<String, String> {
    let query = json!({"size": 10_000, "_source": false}).to_string();
    let path = "/logs-roll/_search";
    let found = ok(cluster, at, Method::POST, path, Some(&query)).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    assert_eq!(
        found["hits"]["total"]["value"],
        hits.len(),
        "one page holds them"
    );
    let text = |hit: &Value, key: &str| hit[key].as_str().unwrap_or_default().to_owned();
    let stored: BTreeMap<String, String> = hits
        .iter()
        .map(|hit| (text(hit, "_id"), text(hit, "_index")))
        .collect();
    assert_eq!(hits.len(), stored.len(), "a document is there twice");
    stored
}

const ROLLOVERS: u64 = 20;

/// Writers on every node while the stream rolls over 20 times: every document is there once, where its answer said, and
/// none is in a backing index that a finished rollover had replaced.
#[tokio::test(flavor = "multi_thread")]
async fn writers_follow_a_stream_through_its_rollovers() {
    let cluster = Cluster::start().await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;
    ok(&cluster, 0, Method::PUT, "/_data_stream/logs-roll", None).await;
    // The generation of the last rollover that was answered; past the last one, the writers stop.
    let rolling = AtomicU64::new(1);

    let writers = (0..cluster.nodes.len()).map(|at| write_until_done(&cluster, at, &rolling));
    let rollovers = async {
        for n in 1..=ROLLOVERS {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let at = usize::try_from(n).expect("a small number") % cluster.nodes.len();
            let rolled = ok(&cluster, at, Method::POST, "/logs-roll/_rollover", None).await;
            assert_eq!(rolled["new_index"], format!(".ds-logs-roll-{:06}", n + 1));
            rolling.store(n + 1, Ordering::SeqCst);
        }
    };
    let (written, ()) = tokio::join!(futures_util::future::join_all(writers), rollovers);

    ok(&cluster, 0, Method::POST, "/logs-roll/_refresh", None).await;
    let mut indices: BTreeMap<String, String> = BTreeMap::new();
    for (id, index, generation) in written.into_iter().flatten() {
        let number: u64 = index
            .rsplit('-')
            .next()
            .and_then(|number| number.parse().ok())
            .expect("a generation");
        assert!(
            number >= generation,
            "{id} is in {index} after rollover to {generation}"
        );
        indices.insert(id, index);
    }
    assert_eq!(stored(&cluster, 1).await, indices);
    let stream = ("logs-roll".to_owned(), ROLLOVERS + 1);
    assert_eq!(streams(&cluster, 2).await, [stream]);
}

/// Writes documents through node `at` until `done`, each with an id of its own: one whose answer was lost may be there
/// or not. Returns the acknowledged ones and their indices.
async fn write_through_a_failover(
    cluster: &Cluster,
    at: usize,
    done: &AtomicBool,
) -> BTreeMap<String, String> {
    let mut written = BTreeMap::new();
    for n in 0.. {
        if done.load(Ordering::SeqCst) {
            break;
        }
        let id = format!("{at}-{n}");
        let path = format!("/logs-roll/_create/{id}");
        let answer = cluster
            .try_call(at, Method::PUT, &path, Some(DOCUMENT))
            .await;
        match answer {
            Ok((StatusCode::CREATED, answer)) => {
                let index = answer["_index"].as_str().expect("an index").to_owned();
                written.insert(id, index);
            }
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    written
}

/// The cluster manager, which holds primaries of the stream too, dies while it rolls the stream over. The stream then
/// has the new backing index or not, and a rollover asked for again works. A primary of the new index that had no
/// replica in sync yet waits for its node, as in OpenSearch; once the node is back, every acknowledged document is
/// there.
#[tokio::test(flavor = "multi_thread")]
async fn a_rollover_during_a_failover_loses_no_document() {
    let mut cluster = Cluster::start().await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;
    ok(&cluster, 0, Method::PUT, "/_data_stream/logs-roll", None).await;
    cluster
        .wait(0, "/_cluster/health", |health| health["status"] == "green")
        .await;
    let manager = cluster.manager(0).await;
    let manager = cluster.node(&manager);
    let mut child = cluster.nodes[manager].child.take().expect("a running node");
    let alive: Vec<usize> = (0..cluster.nodes.len())
        .filter(|at| *at != manager)
        .collect();
    let done = AtomicBool::new(false);

    let writers = alive
        .iter()
        .map(|at| write_through_a_failover(&cluster, *at, &done));
    let failover = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let asked = cluster.try_call(alive[0], Method::POST, "/logs-roll/_rollover", None);
        let kill = async {
            tokio::time::sleep(Duration::from_millis(25)).await;
            child.kill().await.expect("kill the manager");
        };
        let _ = tokio::join!(asked, kill);
        cluster
            .wait(alive[1], "/_cluster/health", |health| {
                health["number_of_nodes"] == alive.len()
            })
            .await;
        let rollover = "/logs-roll/_rollover";
        ok(&cluster, alive[1], Method::POST, rollover, None).await;
        let path = "/logs-roll/_create/last";
        let (status, last) = cluster
            .call(alive[1], Method::PUT, path, Some(DOCUMENT))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{last}");
        done.store(true, Ordering::SeqCst);
        last["_index"].as_str().expect("an index").to_owned()
    };
    let (written, last) = tokio::join!(futures_util::future::join_all(writers), failover);

    let (_, generation) = streams(&cluster, alive[0]).await.remove(0);
    assert!([2, 3].contains(&generation), "{generation}");
    assert_eq!(last, format!(".ds-logs-roll-{generation:06}"));
    let written: BTreeMap<String, String> = written.into_iter().flatten().collect();
    cluster.restart(manager);
    cluster
        .wait(alive[1], "/_cluster/health", |health| {
            health["number_of_nodes"] == alive.len() + 1 && health["status"] == "green"
        })
        .await;
    let refresh = "/logs-roll/_refresh";
    ok(&cluster, alive[0], Method::POST, refresh, None).await;
    let stored = stored(&cluster, alive[1]).await;
    for (id, index) in &written {
        assert_eq!(stored.get(id), Some(index), "{id}");
    }
}
