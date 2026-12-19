//! A search on a rollup index answers as the same search on its source does (ADR 0013).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{job_of, search};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    mapping::Mappings,
    rollup::Job,
    shard::Change,
};

const HOUR: i64 = 3_600_000;
/// 2025-01-01T00:00:00Z.
const T0: i64 = 1_735_689_600_000;

/// A source of two days of readings from three sensors every 10 minutes, with gaps, rolled up hourly into `dst`.
fn rolled_up(dir: &std::path::Path) -> (Engine, Job) {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("src").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "double"}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("src", "0").unwrap();
    for step in 0..(2 * 24 * 6) {
        for sensor in 0..3_i64 {
            if (step + sensor) % 7 == 0 {
                continue;
            }
            let value =
                20.0 + f64::from(u32::try_from((step * 13 + sensor * 7) % 100).unwrap()) / 10.0;
            let source = json!({"t": T0 + step * 600_000, "s": format!("s{sensor}"), "v": value})
                .to_string();
            shard
                .write(&format!("{step}-{sensor}"), |_| Ok(Change::Index(source)))
                .unwrap();
        }
    }
    shard.refresh().unwrap();
    let body = json!({"rollup": {
        "source_index": "src", "target_index": "dst", "description": "",
        "schedule": {"interval": {"period": 1, "unit": "Seconds", "start_time": T0}}, "page_size": 7,
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}, {"terms": {"source_field": "s"}}],
        "metrics": [{"source_field": "v", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}]}]
    }});
    let job = Job::parse("h", body.to_string().as_bytes(), T0).unwrap();
    engine.rollups().create(job.clone(), T0).unwrap();
    engine.run_rollups(T0 + 3 * 24 * HOUR);
    (engine, job)
}

fn source_search(engine: &Engine, body: &Value) -> Value {
    let targets = engine.targets("src").unwrap();
    let text = body.to_string();
    let node = crate::search::request::body(text.as_bytes()).unwrap();
    let request = crate::search::request::search(node.as_ref(), None, None).unwrap();
    Value::Object(
        crate::search::search(&targets, &request)
            .unwrap()
            .aggregations
            .unwrap(),
    )
}

fn rollup_search(
    engine: &Engine,
    job: &Job,
    body: &Value,
) -> Result<Value, crate::error::IndexError> {
    let targets = engine.targets("dst").unwrap();
    search(&targets, job, body.to_string().as_bytes(), None)
        .map(|result| Value::Object(result.aggregations.unwrap_or_default()))
}

/// Equal, with floats compared to a relative 1e-9.
fn assert_same(expected: &Value, actual: &Value, path: &str) {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                assert_same(
                    &a[key],
                    b.get(key).unwrap_or(&Value::Null),
                    &format!("{path}.{key}"),
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert_same(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!(
                (a - b).abs() <= 1e-9 * a.abs().max(1.0),
                "{path}: {a} != {b}"
            );
        }
        _ => assert_eq!(expected, actual, "{path}"),
    }
}

#[rstest]
#[case::per_sensor_two_hours(json!({"size": 0, "aggs": {"s": {"terms": {"field": "s"}, "aggs": {"h": {
    "date_histogram": {"field": "t", "fixed_interval": "2h"},
    "aggs": {"avg": {"avg": {"field": "v"}}, "min": {"min": {"field": "v"}}, "max": {"max": {"field": "v"}},
             "n": {"value_count": {"field": "v"}}, "sum": {"sum": {"field": "v"}}}
}}}}}))]
#[case::daily(json!({"size": 0, "aggs": {"d": {"date_histogram": {"field": "t", "calendar_interval": "1d"},
    "aggs": {"v": {"avg": {"field": "v"}}}}}}))]
#[case::filtered(json!({"size": 0,
    "query": {"bool": {"filter": [{"range": {"t": {"gte": T0 + 12 * HOUR, "lt": T0 + 30 * HOUR}}}, {"terms": {"s": ["s0", "s2"]}}]}},
    "aggs": {"s": {"terms": {"field": "s", "size": 1}}, "avg": {"avg": {"field": "v"}}, "n": {"value_count": {"field": "v"}}}}))]
#[case::by_key(json!({"size": 0, "aggs": {"s": {"terms": {"field": "s", "order": {"_key": "desc"}}}}}))]
fn a_rollup_search_answers_as_the_source_does(#[case] body: Value) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let expected = source_search(&engine, &body);
    let actual = rollup_search(&engine, &job, &body).unwrap();
    assert_same(&expected, &actual, "aggregations");
}

#[rstest]
#[case::no_size(json!({"aggs": {}}), "Rollup search must have size explicitly set to 0, but found -1")]
#[case::size(json!({"size": 10}), "Rollup search must have size explicitly set to 0, but found 10")]
#[case::percentiles(json!({"size": 0, "aggs": {"p": {"percentiles": {"field": "v"}}}}), "The percentiles aggregation is not currently supported in rollups")]
#[case::finer(json!({"size": 0, "aggs": {"h": {"date_histogram": {"field": "t", "fixed_interval": "30m"}}}}), "Edgewit can aggregate rollup job [h] only into date histogram intervals that are multiples of its own")]
#[case::not_a_dimension(json!({"size": 0, "query": {"term": {"v": 1}}}), "The field [v] is not a dimension of rollup job [h]")]
#[case::not_kept(json!({"size": 0, "aggs": {"m": {"min": {"field": "s"}}}}), "Rollup job [h] does not keep [min] for field [s]")]
#[case::full_text(json!({"size": 0, "query": {"match": {"s": "s0"}}}), "The match query is not currently supported in rollups")]
fn what_a_rollup_cannot_answer_is_refused(#[case] body: Value, #[case] reason: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let err = rollup_search(&engine, &job, &body).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str(), err.index.as_deref()),
        (
            ErrorKind::SearchPhaseExecutionException,
            "all shards failed",
            Some("dst")
        )
    );
    let cause = err.detail.unwrap().cause.unwrap();
    assert_eq!(cause.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(cause.reason, reason);
}

#[test]
fn rollup_and_plain_indices_cannot_be_searched_together() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let jobs = [job.clone()];
    assert_eq!(
        job_of(&engine.targets("src").unwrap(), &jobs).unwrap(),
        None
    );
    assert_eq!(
        job_of(&engine.targets("dst").unwrap(), &jobs).unwrap(),
        Some(job)
    );
    let mixed = job_of(&engine.targets("src,dst").unwrap(), &jobs).unwrap_err();
    assert_eq!(mixed.reason, "Not all indices have rollup job");
    let orphan = job_of(&engine.targets("dst").unwrap(), &[]).unwrap_err();
    assert_eq!(orphan.reason, "Not all indices have rollup job");
}
