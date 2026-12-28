use std::sync::Arc;

use edgewit_core::{catalog::Catalog, engine::Engine, error::ErrorKind, settings::IndexSettings};
use rstest::rstest;
use serde_json::json;

use super::*;

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// A single node's engine with index `logs` of `replicas` replicas, and its shard.
fn shard(replicas: u32) -> (tempfile::TempDir, IndexMeta, Arc<Shard>) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let body = format!(r#"{{"settings":{{"number_of_replicas":{replicas}}}}}"#);
    let meta = engine.new_index("logs", body.as_bytes()).unwrap();
    engine.create_index(&meta).unwrap();
    let (meta, shard) = engine.index_for("logs", "1").unwrap();
    (dir, meta, shard)
}

#[rstest]
#[case::default(&[], Wanted::Setting)]
#[case::all(&[("wait_for_active_shards", "all")], Wanted::All)]
#[case::none(&[("wait_for_active_shards", "0")], Wanted::Count(0))]
#[case::two(&[("wait_for_active_shards", "2")], Wanted::Count(2))]
fn wanted_copies(#[case] pairs: &[(&str, &str)], #[case] wanted: Wanted) {
    assert_eq!(ActiveShards::parse(&query(pairs)).unwrap().wanted, wanted);
}

#[rstest]
#[case::negative("-1", "shard count cannot be a negative value")]
#[case::word("some", "cannot parse ActiveShardCount[some]")]
#[case::upper_all("ALL", "cannot parse ActiveShardCount[ALL]")]
#[case::the_setting("index-setting", "cannot parse ActiveShardCount[index-setting]")]
fn bad_counts_are_refused_as_opensearch_refuses_them(#[case] value: &str, #[case] reason: &str) {
    let error = ActiveShards::parse(&query(&[("wait_for_active_shards", value)])).unwrap_err();
    assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(error.cause()["reason"], reason);
}

#[test]
fn the_timeout_defaults_to_a_minute() {
    let active = ActiveShards::parse(&[]).unwrap();
    assert_eq!(active.timeout.limit, Duration::from_secs(60));
    assert_eq!(active.timeout.shown, "1m");
    let active = ActiveShards::parse(&query(&[("timeout", "5s")])).unwrap();
    assert_eq!(active.timeout.limit, Duration::from_secs(5));
    let active = ActiveShards::parse(&query(&[("timeout", "-1")])).unwrap();
    assert_eq!(active.timeout.limit, Duration::ZERO);
}

#[rstest]
#[case::primary_only(0, "1")]
#[case::all_of_one(0, "all")]
#[case::nothing(1, "0")]
fn a_single_node_meets_counts_its_primary_covers(#[case] replicas: u32, #[case] wanted: &str) {
    let (_dir, meta, shard) = shard(replicas);
    let active = ActiveShards::parse(&query(&[("wait_for_active_shards", wanted)])).unwrap();
    active.wait(&meta, &shard).unwrap();
}

#[rstest]
#[case::two("2", "shard count of [2] (have 1, needed 2)")]
#[case::all("all", "shard count of [ALL] (have 1, needed 2)")]
fn missing_copies_fail_once_the_timeout_passes(#[case] wanted: &str, #[case] expected: &str) {
    let (_dir, meta, shard) = shard(1);
    let active = ActiveShards::parse(&query(&[
        ("wait_for_active_shards", wanted),
        ("timeout", "0"),
    ]))
    .unwrap();
    let error = active.wait(&meta, &shard).unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnavailableShardsException);
    assert_eq!(
        error.reason,
        format!("[logs][0] Not enough active copies to meet {expected}. Timeout: [0]")
    );
}

/// A write that does not say how many copies it waits for asks the index.
#[rstest]
#[case::the_primary("1", true)]
#[case::two("2", false)]
#[case::all("all", false)]
fn the_index_says_how_many(#[case] setting: &str, #[case] is_enough: bool) {
    let (_dir, mut meta, shard) = shard(1);
    let settings = json!({"number_of_replicas": 1, "write.wait_for_active_shards": setting});
    meta.settings = IndexSettings::parse(&settings).unwrap();

    let active = ActiveShards::parse(&query(&[("timeout", "0")])).unwrap();

    assert_eq!(active.wait(&meta, &shard).is_ok(), is_enough);
}
