//! Running jobs on an engine: the target's mapping and documents, continuous windows, and failures.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    mapping::Mappings,
    rollup::{Job, jobs::Status},
    shard::Change,
};

const HOUR: i64 = 3_600_000;
/// 2025-01-01T00:00:00Z.
const T0: i64 = 1_735_689_600_000;

fn engine(dir: &std::path::Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("src").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "double"}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    engine
}

/// Indexes readings `(at, sensor, value)` into `src` and refreshes it.
fn put(engine: &Engine, readings: &[(i64, &str, f64)]) {
    let (_, shard) = engine.index_for("src", "0").unwrap();
    for (at, sensor, value) in readings {
        let source = json!({"t": at, "s": sensor, "v": value}).to_string();
        let id = format!("{at}-{sensor}");
        shard.write(&id, |_| Ok(Change::Index(source))).unwrap();
    }
    shard.refresh().unwrap();
}

fn create_job(engine: &Engine, id: &str, extra: &Value) {
    let mut rollup = json!({
        "source_index": "src", "target_index": format!("{id}-dst"), "description": "",
        "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": T0}}, "page_size": 2,
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}, {"terms": {"source_field": "s"}}],
        "metrics": [{"source_field": "v", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}]}]
    });
    for (key, value) in extra.as_object().unwrap() {
        rollup[key] = value.clone();
    }
    let job = Job::parse(id, json!({ "rollup": rollup }).to_string().as_bytes(), T0).unwrap();
    engine.rollups().create(job, T0).unwrap();
}

/// The target's documents, by `t` then `s`.
fn rollups(engine: &Engine, target: &str) -> Vec<Value> {
    let targets = engine.targets(target).unwrap();
    let body = br#"{"size": 1000}"#;
    let node = crate::search::request::body(body).unwrap();
    let request = crate::search::request::search(node.as_ref(), None, None).unwrap();
    let mut docs: Vec<Value> = crate::search::search(&targets, &request)
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit["_source"].clone())
        .collect();
    docs.sort_by_key(|doc| {
        (
            doc["t.date_histogram"].as_i64(),
            doc["s.terms"].as_str().map(str::to_owned),
        )
    });
    docs
}

#[test]
fn a_run_writes_one_document_per_bucket_with_its_metrics() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    put(
        &engine,
        &[
            (T0, "a", 1.0),
            (T0 + 60_000, "a", 3.0),
            (T0, "b", 10.0),
            (T0 + 5 * HOUR, "a", 7.0),
        ],
    );
    create_job(&engine, "r", &json!({}));

    engine.run_rollups(T0 + 10 * HOUR);

    let docs = rollups(&engine, "r-dst");
    assert_eq!(docs.len(), 3);
    assert_eq!(
        docs[0],
        json!({
            "t.date_histogram": T0, "s.terms": "a",
            "v.min": 1.0, "v.max": 3.0, "v.sum": 4.0, "v.value_count": 2, "v.avg.sum": 4.0, "v.avg.value_count": 2,
            "rollup._id": "r", "rollup._doc_count": 2, "rollup._schema_version": 31
        })
    );
    assert_eq!(docs[2]["t.date_histogram"], T0 + 5 * HOUR);
    let entry = engine.rollups().get("r").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Finished));
    assert!(!entry.job.enabled, "a job that is not continuous runs once");
    assert_eq!(entry.meta.stats.documents_processed, 4);
    assert_eq!(entry.meta.stats.rollups_indexed, 3);
    assert_eq!(
        entry.meta.stats.pages_processed, 3,
        "two pages with buckets, and one without"
    );
    let target = engine.catalog().get("r-dst").unwrap();
    assert!(target.settings.rollup_index);
    assert_eq!(
        target.settings.timestamp_field.as_deref(),
        Some("t.date_histogram"),
        "retention can expire old summaries"
    );
}

#[test]
fn running_again_replaces_documents_instead_of_adding_them() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    put(&engine, &[(T0, "a", 1.0)]);
    create_job(&engine, "r", &json!({}));
    engine.run_rollups(T0 + HOUR);
    engine.rollups().set_enabled("r", true, T0 + HOUR).unwrap();
    engine.run_rollups(T0 + 2 * HOUR);
    assert_eq!(rollups(&engine, "r-dst").len(), 1);
}

#[test]
fn a_continuous_job_rolls_up_complete_buckets_once_after_the_delay() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    put(&engine, &[(T0, "a", 1.0), (T0 + HOUR + 1, "a", 2.0)]);
    create_job(&engine, "c", &json!({"continuous": true, "delay": 600_000}));

    engine.run_rollups(T0 + 2 * HOUR + 300_000);
    assert_eq!(
        rollups(&engine, "c-dst").len(),
        1,
        "the second hour ended less than the delay ago"
    );
    let entry = engine.rollups().get("c").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Started));
    assert!(entry.job.enabled);
    assert_eq!(entry.meta.next_window_start, Some(T0 + HOUR));
    let explained = entry.explain();
    assert_eq!(
        explained["rollup_metadata"]["continuous"],
        json!({"next_window_start_time": T0 + HOUR, "next_window_end_time": T0 + 2 * HOUR})
    );

    put(&engine, &[(T0 + 2 * HOUR + 1, "b", 5.0)]);
    engine.run_rollups(T0 + 3 * HOUR + 600_000);
    let docs = rollups(&engine, "c-dst");
    assert_eq!(docs.len(), 3);
    assert_eq!(
        engine.rollups().get("c").unwrap().meta.next_window_start,
        Some(T0 + 3 * HOUR)
    );
}

#[test]
fn a_missing_source_fails_and_disables_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    create_job(&engine, "r", &json!({"source_index": "nope"}));
    engine.run_rollups(T0 + HOUR);
    let entry = engine.rollups().get("r").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Failed));
    assert_eq!(
        entry.meta.failure_reason.as_deref(),
        Some("No indices found for [nope]")
    );
    assert!(!entry.job.enabled);
    assert!(entry.meta.metadata_id.is_some());
}

#[test]
fn a_target_that_is_not_a_rollup_index_fails_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    put(&engine, &[(T0, "a", 1.0)]);
    engine
        .catalog()
        .create(IndexMeta::new("r-dst").unwrap())
        .unwrap();
    create_job(&engine, "r", &json!({}));
    engine.run_rollups(T0 + HOUR);
    let entry = engine.rollups().get("r").unwrap();
    assert_eq!(
        entry.meta.failure_reason.as_deref(),
        Some("Target index [r-dst] is a non rollup index")
    );
}

/// A month starts at midnight in Helsinki, and not all months are as long.
#[test]
fn a_continuous_job_goes_by_months_of_its_time_zone() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let hour = |month_start: i64| month_start - 2 * HOUR;
    let february = T0 + 31 * 24 * HOUR;
    let march = february + 28 * 24 * HOUR;
    put(
        &engine,
        &[
            (hour(february) - 1, "a", 1.0),
            (hour(february), "a", 2.0),
            (hour(march) - 1, "a", 3.0),
        ],
    );
    let dates = json!({"date_histogram": {"source_field": "t", "calendar_interval": "1M", "timezone": "Europe/Helsinki"}});
    create_job(
        &engine,
        "m",
        &json!({"continuous": true, "dimensions": [dates]}),
    );
    engine.run_rollups(hour(march) - 1);
    let next = |engine: &Engine| engine.rollups().get("m").unwrap().meta.next_window_start;
    assert_eq!(next(&engine), Some(hour(february)));
    engine.run_rollups(hour(march));
    assert_eq!(next(&engine), Some(hour(march)));
    let docs = rollups(&engine, "m-dst");
    let shown: Vec<(&Value, &Value)> = docs
        .iter()
        .map(|doc| (&doc["t.date_histogram"], &doc["v.sum"]))
        .collect();
    assert_eq!(
        shown,
        [
            (&json!(hour(T0)), &json!(1.0)),
            (&json!(hour(february)), &json!(5.0))
        ]
    );
}

/// It waits for the first document of its source.
#[test]
fn a_continuous_job_of_an_empty_source_has_not_started() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    create_job(&engine, "c", &json!({"continuous": true}));
    engine.run_rollups(T0 + HOUR);
    let entry = engine.rollups().get("c").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Init));
    assert!(entry.job.enabled);
    let explained = entry.explain();
    assert_eq!(explained["rollup_metadata"].get("continuous"), None);

    put(&engine, &[(T0, "a", 1.0)]);
    engine.run_rollups(T0 + 2 * HOUR);
    let entry = engine.rollups().get("c").unwrap();
    assert_eq!(entry.meta.status, Some(Status::Started));
    assert_eq!(rollups(&engine, "c-dst").len(), 1);
}

/// The state keeps the id that the body gave, or one made for the first run.
#[rstest::rstest]
#[case::given(json!({"metadata_id": "mine"}), Some("mine"))]
#[case::made(json!({}), None)]
fn a_run_has_a_state_of_its_own(#[case] extra: Value, #[case] id: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    create_job(&engine, "r", &extra);
    let before = engine.rollups().get("r").unwrap().explain();
    assert_eq!(before, json!({"metadata_id": id, "rollup_metadata": null}));
    engine.run_rollups(T0 + HOUR);
    let first = engine.rollups().get("r").unwrap().meta.metadata_id.unwrap();
    assert!(id.is_none_or(|id| id == first) && !first.is_empty());
    engine.rollups().set_enabled("r", true, T0 + HOUR).unwrap();
    engine.run_rollups(T0 + 2 * HOUR);
    let entry = engine.rollups().get("r").unwrap();
    assert_eq!(entry.meta.metadata_id, Some(first));
}

/// Summaries of summaries need the same kind of index everywhere.
#[test]
fn rollup_indices_and_others_are_not_read_together() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    put(&engine, &[(T0, "a", 1.0)]);
    create_job(&engine, "r", &json!({}));
    engine.run_rollups(T0 + HOUR);
    create_job(&engine, "z", &json!({"source_index": "src,r-dst"}));
    engine.run_rollups(T0 + HOUR);
    assert_eq!(
        engine
            .rollups()
            .get("z")
            .unwrap()
            .meta
            .failure_reason
            .unwrap(),
        "Source index [src] and [r-dst] are not both rollup indices"
    );
}

/// A node that puts the answers of others together gives a limit's error without a reason, as OpenSearch does.
#[test]
fn a_cluster_search_past_a_limit_asks_for_smaller_windows() {
    let told = super::failure::told(String::new());
    assert!(super::failure::over_limit(&told), "{told}");
    let other = super::failure::told("no such index [src]".to_owned());
    assert_eq!(other, "no such index [src]");
    assert!(!super::failure::over_limit(&other));
}
