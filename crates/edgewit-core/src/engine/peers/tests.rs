//! What an index keeps of its placement settings while the cluster still has nodes that do not know them.

use std::sync::Arc;

use serde_json::{Map, Value};

use super::Peers;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
    routing::Placement,
};

/// A cluster whose oldest node runs this version; it is asked nothing else.
#[derive(Debug)]
struct Oldest(u64, u64);

impl Peers for Oldest {
    fn stats(&self, _: &IndexMeta) -> Result<(u64, u64), IndexError> {
        unreachable!()
    }

    fn aggregate(&self, _: &str, _: &Value) -> Result<Map<String, Value>, String> {
        unreachable!()
    }

    fn index(&self, _: &str, _: Vec<(String, Value)>) -> Result<(), String> {
        unreachable!()
    }

    fn bulk(&self, _: String, _: bool) -> Result<Value, String> {
        unreachable!()
    }

    fn create_index(&self, _: &str, _: Vec<u8>) -> Result<(), String> {
        unreachable!()
    }

    fn adopt_stream(&self, _: &str, _: Vec<u8>) -> Result<(), String> {
        unreachable!()
    }

    fn put_mapping(&self, _: &str, _: Vec<u8>) -> Result<(), IndexError> {
        unreachable!()
    }

    fn put_files(&self, _: &[(String, String)]) -> Result<(), String> {
        unreachable!()
    }

    fn all_have(&self, since: (u64, u64)) -> bool {
        (self.0, self.1) >= since
    }

    fn publish(&self) -> Result<(), String> {
        unreachable!()
    }
}

/// How a cluster whose oldest node runs `version` places the documents of an index created with `body`.
fn created(version: (u64, u64), body: &str) -> Result<Placement, IndexError> {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.set_peers(Arc::new(Oldest(version.0, version.1)));
    engine.create_index(&engine.new_index("logs", body.as_bytes())?)?;
    Ok(engine.catalog().get("logs").unwrap().settings.placement())
}

const ROUTING_SHARDS: &str = r#"{"settings":{"number_of_shards":2,"number_of_routing_shards":4}}"#;
const PARTITION: &str = r#"{"settings":{"number_of_shards":2,"routing_partition_size":2},
    "mappings":{"_routing":{"required":true}}}"#;

#[test]
fn an_older_node_keeps_new_indices_on_the_default_placement() {
    assert_eq!(created((7, 4), ROUTING_SHARDS).unwrap(), Placement::new(2));
    let refused = created((7, 4), PARTITION).unwrap_err();
    assert!(
        refused
            .reason
            .starts_with("[index.routing_partition_size] needs every node of the cluster"),
        "{}",
        refused.reason
    );
}

#[test]
fn a_cluster_of_new_nodes_places_documents_as_asked() {
    let now = (u64::MAX, 0);
    assert_eq!(created(now, ROUTING_SHARDS).unwrap().routing_shards, 4);
    assert_eq!(created(now, PARTITION).unwrap().partition, 2);
}
