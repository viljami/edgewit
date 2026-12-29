use std::{collections::HashSet, sync::Arc};

use serde_json::{Value, json};

use super::{Asked, SUPPORTED, metrics, node_totals, stats};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    shard::Change,
};

mod figures;

fn of<'a>(metrics: &'a [&'a str]) -> Asked<'a> {
    Asked {
        metrics,
        ..Asked::default()
    }
}

#[test]
fn metrics_are_every_supported_one_or_those_named() {
    assert_eq!(metrics("/_stats", None).unwrap(), SUPPORTED);
    assert_eq!(metrics("/_stats/_all", Some("_all")).unwrap(), SUPPORTED);
    assert_eq!(
        metrics("/_stats/store,docs", Some("store,docs")).unwrap(),
        ["docs", "store"]
    );
    assert_eq!(
        metrics("/_stats/docs,_all", Some("docs,_all"))
            .unwrap_err()
            .reason,
        "request [/_stats/docs,_all] contains _all and individual metrics [docs,_all]"
    );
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
    let totals = node_totals(&engine, &of(SUPPORTED)).unwrap();
    assert_eq!(totals["docs"], json!({"count": 0, "deleted": 0}));
    assert_eq!(totals["store"]["size_in_bytes"], 0);
    assert_eq!(totals["indexing"]["is_throttled"], false);
    assert_eq!(
        node_totals(&engine, &of(&["docs"])).unwrap(),
        json!({"docs": {"count": 0, "deleted": 0}})
    );
}

/// A node with the primary of shard 0 and a replica of shard 1.
#[test]
fn primaries_count_apart_from_every_copy() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.number_of_shards = 2;
    meta.settings.number_of_replicas = 1;
    engine.catalog().create(meta.clone()).unwrap();
    for id in 0..10 {
        let id = id.to_string();
        let (_, shard) = engine.index_for("logs", &id).unwrap();
        shard
            .write(&id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
    }
    engine.refresh("logs").unwrap();
    let docs = |of: &Value| of["docs"]["count"].as_u64().unwrap();
    let shard = |number| HashSet::from([(meta.uuid.clone(), number)]);
    engine.set_local_shards(Some(shard(0)));
    let first = docs(&node_totals(&engine, &of(&["docs"])).unwrap());
    assert!((1..10).contains(&first), "{first}");

    engine.set_replica_shards(shard(1));
    assert_eq!(docs(&node_totals(&engine, &of(&["docs"])).unwrap()), 10);
    let stats = stats(&engine, "logs", &of(&["docs"])).unwrap();
    for sums in [&stats["_all"], &stats["indices"]["logs"]] {
        assert_eq!(docs(&sums["primaries"]), first);
        assert_eq!(docs(&sums["total"]), 10);
    }
    assert_eq!(stats["_shards"]["total"], 2);
    assert_eq!(stats["_shards"]["successful"], 2);
}

/// The searches of the groups that are asked for, beside those of the shard.
#[test]
fn searches_by_group() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    engine
        .catalog()
        .create(IndexMeta::new("logs").unwrap())
        .unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    let groups = ["shop", "site"].map(str::to_owned);
    for names in [&groups[..], &groups[..1]] {
        let ran = shard.counters.query(names, || Ok::<_, ()>("found"));
        assert_eq!(ran.unwrap().0, "found");
    }
    assert!(
        shard
            .counters
            .query(&groups, || Err::<(), _>("no"))
            .is_err()
    );

    let search = |groups| {
        let asked = Asked {
            groups,
            ..of(&["search"])
        };
        node_totals(&engine, &asked).unwrap()["search"].take()
    };
    let all = search("s*");
    assert_eq!(
        (&all["query_total"], &all["query_failed"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(all["query_current"], 0);
    assert_eq!(all["groups"]["shop"]["query_total"], 2);
    assert_eq!(all["groups"]["site"]["query_total"], 1);
    assert!(search("").get("groups").is_none());
}
