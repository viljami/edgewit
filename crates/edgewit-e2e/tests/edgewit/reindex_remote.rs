//! `_reindex` that reads from a real OpenSearch (ADR 0136), with its security on: 10,000 documents arrive with their
//! ids and routing, and the counters are those OpenSearch gives for a copy between two indices of its own. OpenSearch's
//! own `_reindex` copies them back out of Edgewit.

use std::{collections::BTreeMap, fmt::Write as _};

use edgewit_e2e::{edgewit_image, opensearch_version};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::server::{Network, Server};

/// Obviously fake, and strong enough for OpenSearch.
const PASSWORD: &str = "changeme-Correct-Horse-7";

const DOCUMENTS: u64 = 10_000;

/// Writes the documents in five requests. Every third has a routing, and every tenth is written twice, so that its
/// version is 2.
async fn write(opensearch: &Server) {
    let settings = json!({"settings": {"number_of_shards": 3, "number_of_replicas": 0}});
    let settings = settings.to_string();
    opensearch.ok(Method::PUT, "/logs", settings).await;
    for part in 0..5 {
        let mut lines = String::new();
        for n in part * DOCUMENTS / 5..(part + 1) * DOCUMENTS / 5 {
            let mut meta = json!({"_id": format!("doc-{n}")});
            if n % 3 == 0 {
                meta["routing"] = format!("site-{}", n % 7).into();
            }
            let source = json!({"n": n, "kind": n % 4, "text": "é \"w\"\n".repeat(usize::try_from(n % 9).expect("small"))});
            for _ in 0..if n % 10 == 0 { 2 } else { 1 } {
                writeln!(lines, "{}\n{source}", json!({"index": meta})).expect("write to a string");
            }
        }
        let answer = opensearch.ok(Method::POST, "/logs/_bulk", lines).await;
        assert_eq!(answer["errors"], false);
    }
    opensearch
        .ok(Method::POST, "/logs/_refresh", String::new())
        .await;
}

/// The counters of a reindex, without how long it took.
fn counters(mut answer: Value) -> Value {
    answer.as_object_mut().expect("an object").remove("took");
    answer
}

/// Every document of `index`: its source and routing, by id.
async fn documents(server: &Server, index: &str) -> BTreeMap<String, (Value, Value)> {
    let path = format!("/{index}/_search?size=10000");
    let found = server.ok(Method::GET, &path, String::new()).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    hits.iter()
        .map(|hit| {
            let id = hit["_id"].as_str().expect("an id").to_owned();
            (id, (hit["_source"].clone(), hit["_routing"].clone()))
        })
        .collect()
}

/// What a copy of `logs` answers, from the remote `host` unless it is `None`.
async fn copy(
    server: &Server,
    host: Option<&str>,
    change: impl Fn(&mut Value),
) -> (StatusCode, Value) {
    let mut body = json!({"source": {"index": "logs"}, "dest": {"index": "copy"}});
    if let Some(host) = host {
        body["source"]["remote"] = json!({"host": host, "username": "admin", "password": PASSWORD});
    }
    change(&mut body);
    let path = "/_reindex?refresh=true";
    server.send(Method::POST, path, body.to_string()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_thousand_documents_are_copied_from_opensearch() {
    let network = Network::create("reindex").await;
    let image = format!("opensearchproject/opensearch:{}", opensearch_version());
    let password = format!("OPENSEARCH_INITIAL_ADMIN_PASSWORD={PASSWORD}");
    let opensearch = [
        "--network",
        &network.0,
        "--network-alias",
        "central",
        "-e",
        "discovery.type=single-node",
        "-e",
        "plugins.security.ssl.http.enabled=false",
        "-e",
        "reindex.remote.allowlist=edge:*",
        "-e",
        &password,
        "-e",
        "OPENSEARCH_JAVA_OPTS=-Xms512m -Xmx512m",
    ];
    let edgewit = [
        "--network",
        &network.0,
        "--network-alias",
        "edge",
        "-e",
        "reindex.remote.allowlist=central:*",
    ];
    let edgewit_image = edgewit_image();
    let login = Some(("admin", PASSWORD));
    let (opensearch, edgewit) = tokio::join!(
        Server::start(&image, &opensearch, login),
        Server::start(&edgewit_image, &edgewit, None)
    );
    write(&opensearch).await;
    let central = Some("http://central:9200");

    // The whole index, and what OpenSearch answers to a copy of its own.
    let (status, theirs) = copy(&opensearch, None, |_| {}).await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    let (status, ours) = copy(&edgewit, central, |_| {}).await;
    assert_eq!(status, StatusCode::OK, "{ours}");
    assert_eq!(ours["created"], DOCUMENTS, "{ours}");
    assert_eq!(counters(ours), counters(theirs));
    let original = documents(&opensearch, "logs").await;
    assert_eq!(original.len() as u64, DOCUMENTS);
    let copied = documents(&edgewit, "copy").await;
    let different = original
        .iter()
        .find(|(id, document)| copied.get(*id) != Some(document));
    assert_eq!(different, None);
    assert_eq!(copied.len(), original.len());

    // And back.
    let from_edgewit = |body: &mut Value| {
        body["source"] = json!({"remote": {"host": "http://edge:9200"}, "index": "copy"});
        body["dest"]["index"] = json!("back");
    };
    let (status, answer) = copy(&opensearch, None, from_edgewit).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["created"], DOCUMENTS, "{answer}");
    let back = documents(&opensearch, "back").await;
    let different = original
        .iter()
        .find(|(id, document)| back.get(*id) != Some(document));
    assert_eq!(different, None);

    // Only what a query matches, and only the fields asked for.
    let some = |body: &mut Value| {
        body["source"]["query"] = json!({"term": {"kind": 1}});
        body["source"]["_source"] = json!(["n"]);
        body["source"]["size"] = json!(700);
        body["dest"]["index"] = json!("some");
    };
    let (_, theirs) = copy(&opensearch, None, some).await;
    let (status, ours) = copy(&edgewit, central, some).await;
    assert_eq!(status, StatusCode::OK, "{ours}");
    assert_eq!(ours["total"], DOCUMENTS / 4, "{ours}");
    assert_eq!(counters(ours), counters(theirs));
    let found = documents(&edgewit, "some").await;
    assert_eq!(found["doc-1"].0, json!({"n": 1}));

    // Again as creates: every document is there already.
    let create = |body: &mut Value| {
        body["conflicts"] = json!("proceed");
        body["dest"]["op_type"] = json!("create");
    };
    let (_, theirs) = copy(&opensearch, None, create).await;
    let (status, ours) = copy(&edgewit, central, create).await;
    assert_eq!(status, StatusCode::OK, "{ours}");
    assert_eq!(ours["version_conflicts"], DOCUMENTS, "{ours}");
    assert_eq!(counters(ours), counters(theirs));

    // The ways it cannot start.
    let unreachable = Some("http://central:9999");
    let (status, answer) = copy(&edgewit, unreachable, |_| {}).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    let error = &answer["error"];
    assert_eq!(error["type"], "http_host_connect_exception", "{answer}");
    let (status, answer) = copy(&edgewit, Some("http://other:9200"), |_| {}).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    let logs = edgewit.container.logs().await;
    assert!(!logs.contains(PASSWORD), "the password is in the logs");
    let wrong = |body: &mut Value| body["source"]["remote"]["password"] = json!("changeme-wrong");
    let (status, answer) = copy(&edgewit, central, wrong).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");
    assert_eq!(answer["error"]["type"], "status_exception", "{answer}");
}
