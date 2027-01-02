//! Document- and field-level security and field masking in a cluster (ADR 0040): a restricted user's searches, counts
//! and gets on a coordinating-only node, whose shards are all on other nodes, show only what the user's roles leave.

use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, central::Central, tls::certificates};

/// The bcrypt hash of `test-password`, at the lowest cost, for speed.
const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

const USERS: &str = "admin:\n  hash: \"HASH\"\n  backend_roles: [admin]\nkirk:\n  hash: \"HASH\"\nuhura:\n  hash: \"HASH\"\nscotty:\n  hash: \"HASH\"\nsulu:\n  hash: \"HASH\"\n";

const ROLES: &str = r#"own_documents:
  cluster_permissions: [cluster_composite_ops_ro, "cluster:admin/opensearch/ql/*", "cluster:admin/opensearch/ppl"]
  index_permissions:
    - index_patterns: [people]
      dls: '{"term": {"owner": "${user.name}"}}'
      fls: ['~ssn']
      masked_fields: [note]
      allowed_actions: [read]
    - index_patterns: ["notes-*"]
      dls: '{"term": {"owner": "${user.name}"}}'
      allowed_actions: [read, "indices:admin/data_stream/get"]
    - index_patterns: [orders]
      dls: '{"term": {"owner": "${user.name}"}}'
      fls: ['~items.hidden_note']
      masked_fields: ['items.secret_sku']
      allowed_actions: [read]
tidies:
  cluster_permissions: [cluster_composite_ops, "indices:data/write/reindex"]
  index_permissions:
    - index_patterns: [people]
      dls: '{"term": {"owner": "kirk"}}'
      allowed_actions: [crud]
    - index_patterns: ["copies-*"]
      allowed_actions: [crud, create_index]
moves:
  cluster_permissions: [cluster_composite_ops, "indices:data/write/reindex", "cluster:admin/ingest/pipeline/*", "cluster:admin/upload_geojson_action", "cluster:admin/knn_*", "restapi:admin/ssl/certs/*"]
  index_permissions:
    - index_patterns: ["inbox", "open-*"]
      allowed_actions: [crud, create_index]
watches:
  cluster_permissions: ["cluster:admin/opendistro/alerting/*", "cluster:admin/opensearch/alerting/*", "cluster:admin/opensearch/securityanalytics/*", "cluster:admin/index/correlation/*", "cluster:admin/opendistro/transform/*", "cluster:admin/opendistro/ad/*", "cluster:admin/opensearch/search_relevance/*", "cluster:admin/opensearch/observability/*", "cluster:admin/opensearch/ml/memory/*", "cluster:admin/opensearch/ml/memory_containers/*", "cluster:admin/opensearch/ml/execute*", "cluster:admin/opensearch/ml/predict/stream", "cluster:admin/opensearch/flow_framework/*"]
sees_all:
  index_permissions:
    - index_patterns: ["*"]
      allowed_actions: [read]
forwards:
  cluster_permissions: ["cluster:admin/edgewit/forward/*"]
  index_permissions:
    - index_patterns: ["logs-*"]
      allowed_actions: [read]
"#;

const MAPPING: &str = "all_access:\n  backend_roles: [admin]\nown_documents:\n  users: [kirk, sulu]\nsees_all:\n  users: [sulu]\nforwards:\n  users: [kirk, uhura]\nwatches:\n  users: [kirk, uhura, scotty]\nmoves:\n  users: [uhura]\ntidies:\n  users: [scotty]\n";

pub fn login(user: &str) -> HeaderValue {
    let encoded = STANDARD.encode(format!("{user}:test-password"));
    HeaderValue::from_str(&format!("Basic {encoded}")).expect("header")
}

/// Mutual TLS between the nodes, and security on, from the same files on every node.
pub fn secured(dir: &Path) -> Vec<(String, String)> {
    let config = dir.join("security");
    std::fs::create_dir_all(&config).expect("security dir");
    for (file, kind, body) in [
        ("internal_users.yml", "internalusers", USERS),
        ("roles.yml", "roles", ROLES),
        ("roles_mapping.yml", "rolesmapping", MAPPING),
    ] {
        let text = format!(
            "_meta:\n  type: {kind}\n  config_version: 2\n{}",
            body.replace("HASH", HASH)
        );
        std::fs::write(config.join(file), text).expect("security file");
    }
    let mut env = certificates(dir);
    env.extend([
        ("EDGEWIT_SECURITY__ENABLED".to_owned(), "true".to_owned()),
        ("EDGEWIT_SECURITY__SOURCE".to_owned(), "files".to_owned()),
        (
            "EDGEWIT_SECURITY__CONFIG_DIR".to_owned(),
            config.display().to_string(),
        ),
    ]);
    env
}

/// `people`, three shards: documents 1..6, the odd ones kirk's, each with an `ssn` and a `note`.
pub async fn people(cluster: &Cluster, at: usize) {
    let index = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {
            "owner": {"type": "keyword"}, "ssn": {"type": "keyword"}, "note": {"type": "keyword"}
        }}
    });
    let (status, created) = cluster
        .call(at, Method::PUT, "/people", Some(&index.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = Vec::new();
    for n in 1..=6 {
        let owner = if n % 2 == 1 { "kirk" } else { "spock" };
        lines.push(json!({"index": {"_index": "people", "_id": n.to_string()}}).to_string());
        lines.push(
            json!({"owner": owner, "ssn": format!("ssn-{n}"), "note": format!("note-{n}")})
                .to_string(),
        );
    }
    let bulk = lines.join("\n") + "\n";
    let (status, answer) = cluster
        .call(at, Method::POST, "/_bulk?refresh=true", Some(&bulk))
        .await;
    assert_eq!(
        (status, &answer["errors"]),
        (StatusCode::OK, &json!(false)),
        "{answer}"
    );
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "green")
        .await;
}

pub fn ids(hits: &Value) -> Vec<String> {
    let mut ids: Vec<String> = hits
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().expect("id").to_owned())
        .collect();
    ids.sort();
    ids
}

/// A source as kirk may read it: kirk's, without `ssn`, with `note` hashed.
pub fn assert_restricted(source: &Value) {
    assert_eq!(source["owner"], "kirk", "{source}");
    assert!(source.get("ssn").is_none(), "{source}");
    let note = source["note"].as_str().expect("note");
    assert_eq!(note.len(), 64, "{source}");
    assert!(!note.starts_with("note-"), "{source}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_user_reads_only_what_the_roles_leave_on_every_node() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    let all = cluster.get(coordinator, "/people/_search?size=10").await;
    assert_eq!(all["hits"]["total"]["value"], 6);

    cluster.auth = Some(login("kirk"));
    let body = json!({"size": 10, "aggs": {"owners": {"terms": {"field": "owner"}}}}).to_string();
    let (status, searched) = cluster
        .call(coordinator, Method::POST, "/people/_search", Some(&body))
        .await;
    let dfs = "/people/_search?search_type=dfs_query_then_fetch";
    let (_, weighed) = cluster
        .call(coordinator, Method::POST, dfs, Some(&body))
        .await;
    let count = cluster.get(coordinator, "/people/_count").await;
    let by_ssn = json!({"query": {"term": {"ssn": "ssn-1"}}}).to_string();
    let (_, hidden) = cluster
        .call(coordinator, Method::POST, "/people/_search", Some(&by_ssn))
        .await;
    let mine = cluster.get(coordinator, "/people/_doc/1").await;
    let (_, theirs) = cluster
        .call(coordinator, Method::GET, "/people/_doc/2", None)
        .await;
    let ids_body = json!({"ids": ["1", "2", "3", "4", "5", "6"]}).to_string();
    let (_, many) = cluster
        .call(coordinator, Method::POST, "/people/_mget", Some(&ids_body))
        .await;

    assert_eq!(status, StatusCode::OK, "{searched}");
    assert_eq!(ids(&searched["hits"]["hits"]), ["1", "3", "5"]);
    for hit in searched["hits"]["hits"].as_array().expect("hits") {
        assert_restricted(&hit["_source"]);
    }
    assert_eq!(
        searched["aggregations"]["owners"]["buckets"],
        json!([{"key": "kirk", "doc_count": 3}])
    );
    assert_eq!(weighed["hits"]["hits"], searched["hits"]["hits"]);
    assert_eq!(count["count"], 3);
    assert_eq!(hidden["hits"]["total"]["value"], 0, "{hidden}");
    assert_restricted(&mine["_source"]);
    assert_eq!(theirs["found"], false, "{theirs}");
    let found: Vec<&Value> = many["docs"]
        .as_array()
        .expect("docs")
        .iter()
        .filter(|doc| doc["found"] == true)
        .collect();
    assert_eq!(found.len(), 3, "{many}");
    for doc in found {
        assert_restricted(&doc["_source"]);
    }
}

/// Each node masks the values before it counts and sorts them, so what nodes send each other has none.
#[tokio::test(flavor = "multi_thread")]
async fn masked_values_are_counted_and_sorted_across_nodes() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    cluster.auth = Some(login("kirk"));
    let notes = json!({"terms": {"field": "note", "order": {"_key": "asc"}}});
    let body = json!({"sort": ["note"], "aggs": {"notes": notes}}).to_string();

    let path = "/people/_search";
    let (_, found) = cluster
        .call(coordinator, Method::POST, path, Some(&body))
        .await;

    let hits = found["hits"]["hits"].as_array().expect("hits");
    let shown: Vec<&Value> = hits.iter().map(|hit| &hit["_source"]["note"]).collect();
    let sorted: Vec<&Value> = hits.iter().map(|hit| &hit["sort"][0]).collect();
    let buckets = found["aggregations"]["notes"]["buckets"].as_array();
    let counted: Vec<&Value> = buckets
        .expect("buckets")
        .iter()
        .map(|b| &b["key"])
        .collect();
    assert_eq!((shown.len(), &shown), (3, &sorted), "{found}");
    assert_eq!(counted, sorted);
    assert!(sorted.is_sorted_by_key(|note| note.as_str()), "{found}");
    assert!(!found.to_string().contains("note-"), "{found}");
}

/// Each node applies the user's roles to the change feed of its shards (ADR 0171).
#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_user_follows_only_what_the_roles_leave_from_every_node() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    let all = cluster.get(coordinator, "/_edgewit/people/_changes").await;
    assert_eq!(all["changes"].as_array().map(Vec::len), Some(6), "{all}");

    cluster.auth = Some(login("kirk"));
    for node in 0..cluster.nodes.len() {
        let mine = cluster.get(node, "/_edgewit/people/_changes").await;

        assert_eq!(ids(&mine["changes"]), ["1", "3", "5"], "{mine}");
        assert_eq!(mine["hidden"], 3, "{mine}");
        assert_eq!(mine["next"], all["next"], "{mine}");
        for change in mine["changes"].as_array().expect("changes") {
            assert_restricted(&change["_source"]);
        }
    }
}

/// A forwarding rule (ADR 0129) reads with the permissions of the user who wrote it.
#[tokio::test(flavor = "multi_thread")]
async fn a_forwarding_rule_sends_only_what_its_user_may_read() {
    let central = Central::start().await;
    let url = format!("http://{}", central.address);
    let env = |dir: &Path| {
        let mut env = secured(dir);
        env.push(("EDGEWIT_FORWARD__TARGETS__CENTRAL__URL".to_owned(), url));
        env
    };
    let mut cluster = Cluster::start_as(env, Some(login("admin"))).await;
    let at = cluster.node("c1");
    for index in ["logs-1", "other"] {
        let path = format!("/{index}/_doc/a?refresh=true");
        let (status, answer) = cluster
            .call(at, Method::PUT, &path, Some(r#"{"n":1}"#))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    let rule = |index: &str| json!({"index": index, "target": "central"}).to_string();
    let path = "/_edgewit/_forward/up";
    cluster.auth = Some(login("uhura"));
    let (status, refused) = cluster
        .call(at, Method::PUT, path, Some(&rule("other")))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let reason = refused["error"]["reason"].as_str().expect("a reason");
    assert!(
        reason.starts_with("no permissions for [indices:data/read/changes]"),
        "{reason}"
    );
    let (status, answer) = cluster
        .call(at, Method::PUT, path, Some(&rule("logs-*")))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster
        .wait(at, path, |rule| rule["indices"][0]["sent"] == 1)
        .await;
    assert_eq!(central.documents("logs-1").len(), 1);
    assert_eq!(central.documents("other").len(), 0);

    // Kirk's roles hide documents and fields, which a rule cannot.
    cluster.auth = Some(login("kirk"));
    let (status, refused) = cluster
        .call(at, Method::PUT, path, Some(&rule("logs-*")))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
}

/// A role that names a data stream covers its backing indices, restrictions included, by either name.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_on_a_data_stream_covers_its_backing_indices() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    let template = r#"{"index_patterns":["notes-*","other-*"],"data_stream":{},"template":{
        "mappings":{"properties":{"owner":{"type":"keyword"}}}}}"#;
    cluster
        .call(0, Method::PUT, "/_index_template/notes", Some(template))
        .await;
    for (stream, id, owner) in [
        ("notes-a", 1, "kirk"),
        ("notes-a", 2, "spock"),
        ("other-a", 1, "kirk"),
    ] {
        let path = format!("/{stream}/_create/{id}?refresh=true");
        let document = json!({"@timestamp": 1, "owner": owner}).to_string();
        let (status, answer) = cluster.call(0, Method::PUT, &path, Some(&document)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    cluster.auth = Some(login("kirk"));
    for name in ["notes-a", "notes-*", ".ds-notes-a-000001"] {
        let found = cluster.get(coordinator, &format!("/{name}/_search")).await;
        assert_eq!(ids(&found["hits"]["hits"]), ["1"], "{name}: {found}");
    }
    let shown = cluster.get(coordinator, "/_data_stream/notes-a").await;
    assert_eq!(shown["data_streams"][0]["name"], "notes-a");
    for (method, path) in [
        (Method::GET, "/other-a/_search"),
        (Method::GET, "/.ds-other-a-000001/_search"),
        (Method::GET, "/_data_stream/other-a"),
        (Method::DELETE, "/_data_stream/notes-a"),
    ] {
        let (status, answer) = cluster.call(coordinator, method, path, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {answer}");
    }
}

/// `orders`, three shards: documents 1..4, the odd ones kirk's, each with `nested` `items` whose `secret_sku` the role
/// masks and whose `hidden_note` the role hides.
async fn orders(cluster: &Cluster, at: usize) {
    let index = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {
            "owner": {"type": "keyword"},
            "items": {"type": "nested", "properties": {
                "name": {"type": "keyword"},
                "secret_sku": {"type": "keyword"},
                "hidden_note": {"type": "keyword"},
                "price": {"type": "integer"}
            }}
        }}
    });
    let (status, created) = cluster
        .call(at, Method::PUT, "/orders", Some(&index.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mut lines = Vec::new();
    for n in 1..=4 {
        let owner = if n % 2 == 1 { "kirk" } else { "spock" };
        lines.push(json!({"index": {"_index": "orders", "_id": n.to_string()}}).to_string());
        lines.push(
            json!({"owner": owner, "items": [
                {"name": "shirt", "secret_sku": format!("SKU-{n}A"), "hidden_note": format!("hn-{n}A"), "price": 10},
                {"name": "hat", "secret_sku": format!("SKU-{n}B"), "hidden_note": format!("hn-{n}B"), "price": 20}
            ]})
            .to_string(),
        );
    }
    let bulk = lines.join("\n") + "\n";
    let (status, answer) = cluster
        .call(at, Method::POST, "/_bulk?refresh=true", Some(&bulk))
        .await;
    assert_eq!(
        (status, &answer["errors"]),
        (StatusCode::OK, &json!(false)),
        "{answer}"
    );
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "green")
        .await;
}

/// A nested object as kirk may read it: `secret_sku` hashed, `hidden_note` gone, the rest shown.
fn assert_restricted_item(item: &Value) {
    assert!(
        item.get("hidden_note").is_none(),
        "fls leaked hidden_note: {item}"
    );
    let sku = item["secret_sku"].as_str().expect("secret_sku");
    assert_eq!(sku.len(), 64, "secret_sku not masked: {item}");
    assert!(
        !sku.starts_with("SKU-"),
        "secret_sku leaked in the clear: {item}"
    );
    assert!(item.get("name").is_some(), "name should be shown: {item}");
}

/// `inner_hits` runs on the data node, which reads `_source` and applies the user's field-level security and masks
/// there, then the coordinating-only node streams the objects back. A restricted user's `inner_hits` and `_field_caps`
/// must carry those limits across nodes, as a plain search does (ADR 0040, ADR 0117).
#[tokio::test(flavor = "multi_thread")]
async fn inner_hits_and_field_caps_stay_restricted_across_nodes() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    orders(&cluster, coordinator).await;

    cluster.auth = Some(login("kirk"));
    let body = json!({
        "query": {"nested": {"path": "items", "query": {"match_all": {}}, "inner_hits": {}}}
    })
    .to_string();
    let (status, searched) = cluster
        .call(coordinator, Method::POST, "/orders/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{searched}");

    // DLS: only kirk's documents (1 and 3), across all three shards.
    assert_eq!(ids(&searched["hits"]["hits"]), ["1", "3"], "{searched}");
    let mut inner_objects = 0;
    for hit in searched["hits"]["hits"].as_array().expect("hits") {
        assert_eq!(hit["_source"]["owner"], "kirk", "{hit}");
        let objects = hit["inner_hits"]["items"]["hits"]["hits"]
            .as_array()
            .expect("inner hits");
        assert!(!objects.is_empty(), "inner_hits missing: {hit}");
        for object in objects {
            assert_restricted_item(&object["_source"]);
            inner_objects += 1;
        }
    }
    assert_eq!(
        inner_objects, 4,
        "two kirk documents, two items each: {searched}"
    );

    // A nested query on the masked field finds nothing, as in OpenSearch.
    let by_sku = json!({
        "query": {"nested": {"path": "items", "query": {"term": {"items.secret_sku": "SKU-1A"}}}}
    })
    .to_string();
    let (_, matched) = cluster
        .call(coordinator, Method::POST, "/orders/_search", Some(&by_sku))
        .await;
    assert_eq!(matched["hits"]["total"]["value"], 0, "{matched}");

    // FLS: the hidden nested field is absent from _field_caps on the coordinating node.
    let caps = cluster
        .get(coordinator, "/orders/_field_caps?fields=items.*")
        .await;
    let fields = caps["fields"].as_object().expect("fields");
    assert!(
        !fields.contains_key("items.hidden_note"),
        "fls-hidden field leaked through _field_caps: {caps}"
    );
    assert!(fields.contains_key("items.name"), "{caps}");
}
