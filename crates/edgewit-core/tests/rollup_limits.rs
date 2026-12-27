//! A rollup job whose page of windows passes `search.max_buckets` goes on with smaller pages. The limit is the
//! process's, so this file holds one test and runs alone.

use std::sync::Arc;

use edgewit_core::{
    aggs,
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    mapping::Mappings,
    rollup::{Job, jobs::Status},
    shard::Change,
};
use serde_json::json;

const HOUR: i64 = 3_600_000;
/// 2025-01-01T00:00:00Z.
const T0: i64 = 1_735_689_600_000;

#[test]
fn a_page_with_too_many_buckets_is_halved() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("src").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "double"}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("src", "0").unwrap();
    for hour in 0..4 {
        for sensor in ["a", "b"] {
            let at = T0 + hour * HOUR;
            let source = json!({"t": at, "s": sensor, "v": 1.0}).to_string();
            shard
                .write(&format!("{at}-{sensor}"), |_| Ok(Change::Index(source)))
                .unwrap();
        }
    }
    shard.refresh().unwrap();
    let job = |id: &str| {
        let body = json!({"rollup": {
            "source_index": "src", "target_index": format!("{id}-dst"), "description": "",
            "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": T0}}, "page_size": 8,
            "dimensions": [
                {"date_histogram": {"source_field": "t", "fixed_interval": "1h"}},
                {"terms": {"source_field": "s"}}
            ],
            "metrics": [{"source_field": "v", "metrics": [{"sum": {}}]}]
        }});
        Job::parse(id, body.to_string().as_bytes(), T0).unwrap()
    };

    // Four hours of two sensors are 8 buckets, which come in one page when there may be that many.
    aggs::set_max_buckets(6);
    engine.rollups().create(job("halved"), T0).unwrap();
    engine.run_rollups(T0 + 10 * HOUR);
    let entry = engine.rollups().get("halved").unwrap();
    assert_eq!(
        entry.meta.status,
        Some(Status::Finished),
        "{:?}",
        entry.meta
    );
    assert_eq!(entry.meta.stats.rollups_indexed, 8);
    assert_eq!(
        entry.meta.stats.pages_processed, 3,
        "two pages of four buckets, and one without"
    );

    // No page is small enough, and the job says why.
    aggs::set_max_buckets(0);
    engine.rollups().create(job("refused"), T0).unwrap();
    engine.run_rollups(T0 + 10 * HOUR);
    let entry = engine.rollups().get("refused").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Failed), "{:?}", entry.meta);
    let reason = entry.meta.failure_reason.unwrap_or_default();
    assert!(reason.contains("too many buckets"), "{reason}");
}
