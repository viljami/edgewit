use std::sync::Arc;

use serde_json::json;

use super::{SUPPORTED, metrics, node_totals};
use crate::{catalog::Catalog, engine::Engine};

#[test]
fn metrics_are_every_supported_one_or_those_named() {
    assert_eq!(
        metrics("/_stats", None).unwrap(),
        ["docs", "store", "indexing", "search", "refresh"]
    );
    assert_eq!(metrics("/_stats/_all", Some("_all")).unwrap().len(), 5);
    assert_eq!(
        metrics("/_stats/store,docs", Some("store,docs")).unwrap(),
        ["docs", "store"]
    );
    assert!(metrics("/_stats/merge", Some("merge")).unwrap().is_empty());
    assert_eq!(
        metrics("/_stats/a,b", Some("a,b")).unwrap_err().reason,
        "request [/_stats/a,b] contains unrecognized metrics: [a, b]"
    );
}

#[test]
fn a_node_without_indices_reports_zero_totals() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let totals = node_totals(&engine, SUPPORTED).unwrap();
    assert_eq!(totals["docs"], json!({"count": 0, "deleted": 0}));
    assert_eq!(totals["store"]["size_in_bytes"], 0);
    assert_eq!(totals["indexing"]["is_throttled"], false);
    assert_eq!(
        node_totals(&engine, &["docs"]).unwrap(),
        json!({"docs": {"count": 0, "deleted": 0}})
    );
}
