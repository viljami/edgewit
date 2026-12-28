//! A search on a rollup index answers as the same search on its source does (ADR 0013).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{fields::Fields, pick, rewrite};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::{Engine, index_from},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
    rollup::Job,
    search::{SearchResult, request},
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

/// The aggregations of a search on `expr`, rewritten for one of `jobs`.
fn rollup_search(
    engine: &Engine,
    expr: &str,
    jobs: &[Job],
    body: &Value,
) -> Result<SearchResult, IndexError> {
    let targets = engine.targets(expr).unwrap();
    let mut indices: Vec<&IndexMeta> = targets.iter().map(|(meta, _)| meta).collect();
    indices.dedup_by(|one, other| one.name == other.name);
    let text = body.to_string();
    let node = request::body(text.as_bytes())?;
    let mut parsed = request::search(node.as_ref(), None, None)?;
    rewrite(&indices, jobs, &mut parsed, text.as_bytes(), false)?;
    crate::search::search(&targets, &parsed)
}

fn aggregations(found: SearchResult) -> Value {
    Value::Object(found.aggregations.unwrap_or_default())
}

/// The error as OpenSearch gives it for a shard.
fn refusal(error: &IndexError) -> Value {
    let cause = error
        .detail
        .as_ref()
        .and_then(|detail| detail.cause.as_ref());
    let cause = cause.map_or(error, |cause| cause);
    json!({"status": 400, "type": cause.kind.as_str(), "reason": cause.reason})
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
    let found = rollup_search(&engine, "dst", &[job], &body).unwrap();
    assert_same(&expected, &aggregations(found), "aggregations");
}

#[rstest]
#[case::no_size(json!({"aggs": {}}), "Rollup search must have size explicitly set to 0, but found -1")]
#[case::size(json!({"size": 10}), "Rollup search must have size explicitly set to 0, but found 10")]
#[case::bare_words(json!({"size": 0, "query": {"query_string": {"query": "s0"}}}), BARE)]
#[case::bare_beside_named(json!({"size": 0, "query": {"query_string": {"query": "s:s0 s1"}}}), BARE)]
#[case::every_field(json!({"size": 0, "query": {"query_string": {"query": "s0", "fields": ["*"]}}}), BARE)]
#[case::no_fields(json!({"size": 0, "query": {"query_string": {"query": "s0", "fields": []}}}), BARE)]
#[case::values(json!({"size": 0, "query": {"range": {"v": {"gte": 5}}}}), "Could not find a rollup job that can answer this query because [missing grouping on v]")]
fn what_a_rollup_cannot_answer_is_refused(#[case] body: Value, #[case] reason: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let err = rollup_search(&engine, "dst", &[job], &body).unwrap_err();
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

/// What Edgewit says of a text whose words have no field.
const BARE: &str = "Edgewit needs the fields of a [query_string] on a rollup index: name them in [query], [default_field] or [fields], without wildcards";

#[test]
fn rollup_and_plain_indices_cannot_be_searched_together() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let body = json!({"size": 0, "aggs": {"n": {"value_count": {"field": "v"}}}});
    let reason = |expr: &str, jobs: &[Job]| {
        let error = rollup_search(&engine, expr, jobs, &body).unwrap_err();
        refusal(&error)["reason"].clone()
    };
    assert_eq!(reason("src,dst", &[job]), "Not all indices have rollup job");
    let found = rollup_search(&engine, "src", &[], &body).unwrap();
    assert_eq!(aggregations(found)["n"], json!({"value": 740}));
}

/// The target of an older release does not name its jobs.
#[test]
fn a_target_without_jobs_has_those_that_write_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let names = ["dst".to_owned()];
    let forget = |meta: &mut IndexMeta| {
        meta.mappings.meta = None;
        Ok(())
    };
    engine.catalog().update(&names, forget).unwrap();
    let body = json!({"size": 0, "aggs": {"n": {"value_count": {"field": "v"}}}});
    let mut other = job.clone();
    other.target_index = "else".to_owned();
    let error = rollup_search(&engine, "dst", &[other.clone()], &body).unwrap_err();
    assert_eq!(
        refusal(&error)["reason"],
        "No rollup job associated with target_index"
    );
    let found = rollup_search(&engine, "dst", &[other, job], &body).unwrap();
    assert_eq!(aggregations(found)["n"], json!({"value": 740}));
}

/// Of two jobs the one with the wider buckets, and with the same width the last by its id, as in OpenSearch.
#[test]
fn the_job_with_the_fewest_documents_answers() {
    let dates = |interval: &str| {
        json!({"source_index": "a", "target_index": "b", "description": "", "page_size": 1,
        "schedule": {"interval": {"period": 1, "unit": "Days"}},
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": interval}}]})
    };
    let job = |id: &str, interval: &str| {
        let body = json!({"rollup": dates(interval)}).to_string();
        Job::parse(id, body.as_bytes(), 0).unwrap()
    };
    let mut asked = Fields::default();
    asked.path("t", super::fields::Use::AnyGroups);
    let picked = |jobs: Vec<Job>| pick(&[jobs], &asked).unwrap().id.clone();
    assert_eq!(
        picked(vec![job("a", "1h"), job("b", "1d"), job("c", "2h")]),
        "b"
    );
    assert_eq!(picked(vec![job("b", "1h"), job("a", "60m")]), "b");
    assert_eq!(picked(vec![job("a", "x"), job("b", "1h")]), "b");
}

/// Nor is a job picked: every summary is a document then.
#[test]
fn a_search_that_names_no_field_stays_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let target = engine.catalog().get("dst").unwrap();
    for query in [json!({}), json!({"query": {"match_all": {}}})] {
        let mut body = query;
        body["size"] = json!(0);
        let text = body.to_string();
        let node = request::body(text.as_bytes()).unwrap();
        let mut parsed = request::search(node.as_ref(), None, None).unwrap();
        let jobs = std::slice::from_ref(&job);
        let sent = rewrite(&[&target], jobs, &mut parsed, text.as_bytes(), false).unwrap();
        assert_eq!(sent, None, "{body}");
    }
}

/// The cluster setting `plugins.rollup.search.search_all_jobs`: the job without the field cannot answer.
#[rstest]
#[case::the_last_of_equal_ones(false, json!(["h"]))]
#[case::every_job_that_can(true, json!(["b", "h"]))]
fn a_search_reads_one_job_or_all(#[case] searches_all: bool, #[case] expected: Value) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    // A target that does not say whose it is has those of the list.
    let mut target = IndexMeta::clone(&engine.catalog().get("dst").unwrap());
    target.mappings.meta = None;
    let another = |id: &str, field: &str| {
        let mut job = job.clone();
        job.id = id.to_owned();
        let written = serde_json::to_string(&job).unwrap();
        serde_json::from_str::<Job>(&written.replace(r#""s""#, &format!("{field:?}"))).unwrap()
    };
    let jobs = [another("b", "s"), job.clone(), another("c", "other")];
    let query = json!({"match_all": {}});
    let text = json!({"size": 0, "query": query, "aggs": {"s": {"terms": {"field": "s"}}}});
    let text = text.to_string();
    let node = request::body(text.as_bytes()).unwrap();
    let mut parsed = request::search(node.as_ref(), None, None).unwrap();
    let sent = rewrite(
        &[&target],
        &jobs,
        &mut parsed,
        text.as_bytes(),
        searches_all,
    )
    .unwrap();
    let sent: Value = serde_json::from_slice(&sent.unwrap()).unwrap();
    assert_eq!(
        sent["query"]["bool"]["filter"][0]["terms"]["rollup._id"],
        expected
    );
}

/// OpenSearch 3.10.1 fails an order by an average with a 500.
#[test]
fn buckets_are_ordered_by_an_average() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, job) = rolled_up(dir.path());
    let body = json!({"size": 0, "aggs": {"s": {
        "terms": {"field": "s", "order": {"m": "desc"}}, "aggs": {"m": {"avg": {"field": "v"}}}
    }}});
    let expected = source_search(&engine, &body);
    let found = rollup_search(&engine, "dst", &[job], &body).unwrap();
    assert_same(&expected, &aggregations(found), "aggregations");
}

/// Jobs that OpenSearch 3.10.1 ran over the same documents, with what came of each, and searches of their targets with
/// its answers. The compat tests ask it again.
const LIST: &str = include_str!("../runs.json");

/// An engine with the indices of the list, the runs one after the other, and what each came to.
fn listed(engine: &Engine, list: &Value) -> Vec<String> {
    let create = |name: &str, body: &Value| {
        let meta = index_from(name, body.to_string().as_bytes()).unwrap();
        engine.catalog().create(meta).unwrap();
    };
    create("rl-source", &json!({"mappings": list["mappings"]}));
    for (name, body) in list["indices"].as_object().unwrap() {
        create(name, body);
    }
    let (_, shard) = engine.index_for("rl-source", "0").unwrap();
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        let source = document.to_string();
        let written = shard.write(&id.to_string(), |_| Ok(Change::Index(source)));
        written.unwrap();
    }
    shard.refresh().unwrap();
    let mut others = Vec::new();
    for (at, runs) in list["runs"].as_array().unwrap().iter().enumerate() {
        for run in runs.as_array().unwrap() {
            let name = run[0].as_str().unwrap();
            let mut job = json!({
                "source_index": "rl-source", "target_index": format!("rl-t-{name}"), "description": "d",
                "page_size": 100, "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 0}}
            });
            for (key, value) in run[1].as_object().unwrap() {
                job[key] = value.clone();
            }
            let body = json!({ "rollup": job }).to_string();
            let job = Job::parse(&format!("rl-{name}"), body.as_bytes(), 0).unwrap();
            engine.rollups().create(job, 0).unwrap();
        }
        engine.run_rollups(i64::try_from(at + 1).unwrap() * HOUR);
        for run in runs.as_array().unwrap() {
            let id = format!("rl-{}", run[0].as_str().unwrap());
            let state = engine.rollups().get(&id).unwrap().explain()["rollup_metadata"].clone();
            let found = json!({
                "status": state["status"], "failure": state["failure_reason"],
                "pages": state["stats"]["pages_processed"], "documents": state["stats"]["documents_processed"],
                "rollups": state["stats"]["rollups_indexed"],
            });
            if found != run[2] {
                others.push(format!("{id}\n  {}\n  {found}", run[2]));
            }
        }
    }
    others
}

#[test]
fn jobs_and_searches_come_to_what_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let list: Value = serde_json::from_str(LIST).unwrap();
    let mut others = listed(&engine, &list);
    // The server reads the values of a lookup before the search.
    let is_lookup = |body: &Value| body.pointer("/query/terms/k/index").is_some();
    let searches = list["searches"].as_array().unwrap().iter();
    for case in searches.filter(|case| !is_lookup(&case[1])) {
        let found = match rollup_search(&engine, case[0].as_str().unwrap(), &[], &case[1]) {
            Ok(found) => {
                json!({"total": found.total.map(|(total, _)| total), "aggregations": found.aggregations})
            }
            Err(error) => refusal(&error),
        };
        if found != case[2] {
            others.push(format!("{} {}\n  {}\n  {found}", case[0], case[1], case[2]));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
