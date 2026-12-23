//! Moving a single node's indices into a cluster (ADR 0025): a node that starts with a single node's `data_dir`
//! joins empty and then restores its indices into the cluster, where every node sees them.

use std::{path::Path, sync::Arc};

use edgewit::cluster::import::prepare;
use edgewit_core::{
    bulk::{self, Action, Operation, Payload},
    catalog::Catalog,
    engine::Engine,
    if_match::IfMatch,
    settings::Update,
};
use http::Method;
use rstest::rstest;
use serde_json::{Value, json};

use super::Cluster;

/// A single node's `data_dir` with the read-only `old` (two shards, `n` mapped) holding documents 0 to 24, and the
/// hidden `hid` holding document 0.
fn single_node(data_dir: &Path) -> Engine {
    let engine = Engine::new(
        Arc::new(Catalog::open(data_dir).unwrap()),
        data_dir,
        15 << 20,
    );
    engine.recover().unwrap();
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 1},
        "mappings": {"properties": {"n": {"type": "long"}}},
        "aliases": {"old-alias": {}},
    });
    engine
        .create_index(
            &engine
                .new_index("old", body.to_string().as_bytes())
                .unwrap(),
        )
        .unwrap();
    let hidden = br#"{"settings":{"index.hidden":true}}"#;
    engine
        .create_index(&engine.new_index("hid", hidden).unwrap())
        .unwrap();
    let operations = (0..25)
        .map(|n| ("old", n))
        .chain([("hid", 0)])
        .map(|(index, n)| Operation {
            action: Action::Index,
            index: index.into(),
            id: Some(n.to_string()),
            payload: Payload::Source(json!({"n": n}).to_string()),
            pipeline: None,
            if_match: IfMatch::default(),
            routing: None,
        })
        .collect();
    let items = bulk::execute(&engine, operations, true, &|_, _| Ok(())).unwrap();
    assert!(items.iter().all(|item| item.result.is_ok()));
    engine.commit_all().unwrap();
    let block = Update::block("read_only").unwrap();
    engine
        .catalog()
        .update_resolved("old", None, |meta| meta.update_settings(&block))
        .unwrap();
    engine
}

/// Also when the node starts to encrypt what it holds as it joins (ADR 0160).
#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_single_nodes_indices_move_into_the_cluster_it_joins(
    #[values(false, true)] sealed: bool,
) {
    let mut cluster = Cluster::start().await;
    drop(single_node(&cluster.dir.path().join("n4")));
    if sealed {
        super::encryption::encrypt(&mut cluster);
    }

    let joined = cluster.add_data_node("n4");
    cluster.wait_for_nodes(0, 5).await;
    let count = cluster
        .wait(0, "/old-alias/_count", |count| count["count"] == 25)
        .await;
    assert_eq!(count["count"], 25, "{count}");
    let health = cluster
        .wait(
            joined,
            "/_cluster/health?wait_for_status=green&timeout=1s",
            |health| health["status"] == "green",
        )
        .await;
    assert_eq!(health["status"], "green", "{health}");
    for at in [0, 3, joined] {
        let (status, doc) = cluster.call(at, Method::GET, "/old/_doc/24", None).await;
        assert_eq!(status, http::StatusCode::OK, "{doc}");
        assert_eq!(doc["_source"]["n"], 24, "{doc}");
    }
    cluster
        .wait(joined, "/_cluster/health", |_| {
            !cluster.dir.path().join("n4/import").exists()
        })
        .await;
    // The copy is gone, so everything it held is in the cluster.
    assert_eq!(cluster.get(0, "/hid/_count").await["count"], 1);
    let settings = cluster.get(0, "/hid/_settings").await;
    assert_eq!(settings["hid"]["settings"]["index"]["hidden"], "true");
    let settings = cluster.get(0, "/old/_settings").await;
    let blocks = &settings["old"]["settings"]["index"]["blocks"];
    assert_eq!(blocks["read_only"], "true", "{settings}");
}

/// The names of the indices `engine` has, hidden ones included.
fn names(engine: &Engine) -> Vec<String> {
    let indices = engine.catalog().list();
    indices.into_iter().map(|meta| meta.name).collect()
}

/// Before the node joins, its indices are removed only once the import holds all of them.
#[test]
fn the_old_indices_go_once_the_import_holds_them() {
    let data = tempfile::tempdir().unwrap();
    let engine = single_node(data.path());

    // A file where the copy goes: nothing can be copied.
    let import = data.path().join("import");
    std::fs::write(&import, "").unwrap();
    prepare(&engine, data.path()).unwrap_err();
    assert_eq!(names(&engine), ["hid", "old"]);

    std::fs::remove_file(&import).unwrap();
    assert!(prepare(&engine, data.path()).unwrap());
    let plan = std::fs::read(import.join("plan.json")).unwrap();
    let plan: Vec<Value> = serde_json::from_slice(&plan).unwrap();
    let planned: Vec<&Value> = plan.iter().map(|entry| &entry["name"]).collect();
    assert_eq!(planned, ["hid", "old"]);
    assert_eq!(names(&engine), Vec::<String>::new());
}
