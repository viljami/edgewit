use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Document, Reads, owners, prepare, resolve, write};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::{Engine, index_from},
    rollup::Job,
};

const SOURCE: Reads = Reads { rolled_up: false };

/// An engine with the indices `indices`, each with its create body.
struct Case {
    _dir: tempfile::TempDir,
    engine: Engine,
}

fn with(indices: &Value) -> Case {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    for (name, body) in indices.as_object().unwrap() {
        let meta = index_from(name, body.to_string().as_bytes()).unwrap();
        engine.catalog().create(meta).unwrap();
    }
    Case { _dir: dir, engine }
}

fn job(id: &str, more: &Value) -> Job {
    let mut job = json!({
        "source_index": "src", "target_index": "dst", "description": "d", "page_size": 10,
        "schedule": {"interval": {"period": 1, "unit": "Days", "start_time": 0}},
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}]
    });
    for (name, value) in more.as_object().unwrap() {
        job[name] = value.clone();
    }
    Job::parse(id, json!({ "rollup": job }).to_string().as_bytes(), 0).unwrap()
}

impl Case {
    fn prepare(&self, job: &Job) -> Result<String, String> {
        let mappings =
            json!({"mappings": {"properties": {"t": {"type": "date"}, "s": {"type": "keyword"}}}});
        let source = index_from("src", mappings.to_string().as_bytes()).unwrap();
        prepare(&self.engine, job, &source, SOURCE)
    }

    fn index(&self, name: &str) -> IndexMeta {
        self.engine.catalog().get(name).unwrap()
    }
}

#[test]
fn a_target_is_made_for_its_job() {
    let case = with(&json!({}));
    let job = job(
        "j",
        &json!({
            "target_index_settings": {"index.number_of_replicas": 0, "index.number_of_shards": 2},
            "metrics": [{"source_field": "o.v", "metrics": [{"avg": {}}, {"min": {}}, {"cardinality": {"precision_threshold": 100}}]}]
        }),
    );
    assert_eq!(case.prepare(&job).unwrap(), "dst");
    let made = case.index("dst");
    assert_eq!(made.settings.number_of_shards, 2);
    assert!(made.settings.rollup_index);
    assert_eq!(
        made.settings.timestamp_field.as_deref(),
        Some("t.date_histogram")
    );
    let shown = made.mappings.render();
    let of = |kind: &str| json!({ "type": kind });
    assert_eq!(
        shown["properties"],
        json!({
            "t": {"properties": {"date_histogram": of("date")}},
            "o": {"properties": {"v": {"properties": {
                "avg": {"properties": {"sum": of("double"), "value_count": of("long")}}, "min": of("double"),
                "hll": {"type": "hll", "precision": 10}
            }}}},
            "rollup": {"properties": {"_id": of("keyword"), "_doc_count": of("long"), "_schema_version": of("long")}}
        })
    );
    assert_eq!(shown["_meta"], json!({"rollups": {"j": job.render(None)}}));
}

/// The groups of terms keep the type of their field.
#[rstest]
#[case("date", "date")]
#[case("date_nanos", "date")]
#[case("boolean", "boolean")]
#[case("byte", "long")]
#[case("short", "long")]
#[case("integer", "long")]
#[case("long", "long")]
#[case("unsigned_long", "unsigned_long")]
#[case("half_float", "double")]
#[case("float", "double")]
#[case("double", "double")]
#[case("keyword", "keyword")]
#[case("ip", "keyword")]
fn terms_have_a_type_for_their_values(#[case] field: &str, #[case] kept: &str) {
    let case = with(&json!({}));
    let source = json!({"mappings": {"properties": {"t": {"type": "date"}, "g": {"type": field}}}});
    let source = index_from("src", source.to_string().as_bytes()).unwrap();
    let job = job(
        "j",
        &json!({"dimensions": [
            {"date_histogram": {"source_field": "t", "fixed_interval": "1h"}},
            {"terms": {"source_field": "g"}},
            {"histogram": {"source_field": "g", "interval": 5, "target_field": "h"}}
        ]}),
    );
    prepare(&case.engine, &job, &source, SOURCE).unwrap();
    let shown = case.index("dst").mappings.render();
    assert_eq!(
        shown.pointer("/properties/g/properties/terms/type"),
        Some(&json!(kept))
    );
    assert_eq!(
        shown.pointer("/properties/h/properties/histogram/type"),
        Some(&json!("double"))
    );
}

#[test]
fn another_job_adds_its_fields_to_a_target() {
    let case = with(&json!({}));
    let first = job("j", &json!({}));
    case.prepare(&first).unwrap();
    let before = case.index("dst");
    case.prepare(&first).unwrap();
    assert_eq!(
        case.index("dst"),
        before,
        "nothing changes for the same job"
    );
    let second = job(
        "k",
        &json!({"metrics": [{"source_field": "v", "metrics": [{"max": {}}]}]}),
    );
    assert_eq!(case.prepare(&second).unwrap(), "dst");
    let index = case.index("dst");
    let jobs: Vec<&String> = owners(&index).map(|(id, _)| id).collect();
    assert_eq!(jobs, ["j", "k"]);
    let shown = index.mappings.render();
    assert!(shown.pointer("/properties/v/properties/max").is_some());

    // The job of the same id with other fields.
    let changed = job(
        "j",
        &json!({"metrics": [{"source_field": "v", "metrics": [{"min": {}}]}]}),
    );
    case.prepare(&changed).unwrap();
    let index = case.index("dst");
    let kept = owners(&index).next().unwrap().1;
    assert_eq!(kept["metrics"], changed.render(None)["metrics"]);
}

#[test]
fn a_target_with_other_types_is_refused() {
    let case = with(&json!({"dst": {
        "mappings": {"properties": {"t": {"type": "keyword"}}}
    }}));
    let rolled_up = |meta: &mut IndexMeta| {
        meta.settings.rollup_index = true;
        Ok(())
    };
    let names = ["dst".to_owned()];
    case.engine.catalog().update(&names, rolled_up).unwrap();
    let why = "Failed to update mappings of target index [dst] with rollup job";
    assert_eq!(case.prepare(&job("j", &json!({}))).unwrap_err(), why);
}

/// An index behind an alias becomes a rollup index, whatever it was.
#[test]
fn an_alias_leads_to_its_write_index() {
    let case = with(&json!({"one": {"aliases": {"dst": {}}}}));
    assert_eq!(case.prepare(&job("j", &json!({}))).unwrap(), "one");
    assert!(case.index("one").settings.rollup_index);
}

#[test]
fn the_other_indices_of_an_alias_are_of_the_job_alone() {
    let alias = json!({"aliases": {"dst": {}}});
    let write = json!({"aliases": {"dst": {"is_write_index": true}}});
    let case = with(&json!({ "one": alias, "two": write }));
    let (own, other) = (job("j", &json!({})), job("k", &json!({})));
    let refused = |job: &Job| case.prepare(job).unwrap_err();
    let wrong = "Backing index [one] has to have owner rollup job with id:[j]";
    assert_eq!(refused(&own), wrong);
    let own_to = |job: &Job| Job {
        target_index: "one".to_owned(),
        ..job.clone()
    };
    let rolled_up = |meta: &mut IndexMeta| {
        meta.settings.rollup_index = true;
        Ok(())
    };
    case.engine
        .catalog()
        .update(&["one".to_owned()], rolled_up)
        .unwrap();
    case.prepare(&own_to(&own)).unwrap();
    assert_eq!(case.prepare(&own).unwrap(), "two");
    assert_eq!(
        refused(&other),
        "Backing index [one] has to have owner rollup job with id:[k]"
    );
    case.prepare(&own_to(&other)).unwrap();
    assert_eq!(
        refused(&own),
        "Backing index [one] has multiple rollup job owners"
    );
}

#[test]
fn a_name_may_be_a_template() {
    let ctx = json!({"source_index": "logs"});
    assert_eq!(resolve("{{ctx.source_index}}-r", &ctx).unwrap(), "logs-r");
    assert_eq!(resolve("plain", &ctx).unwrap(), "plain");
    assert!(resolve("{{#ctx}}", &ctx).is_err());
}

#[test]
fn a_document_that_cannot_be_written_fails_the_job() {
    let case = with(&json!({"dst": {"mappings": {"properties": {"n": {"type": "long"}}}}}));
    let document = |n: Value| Document {
        id: "1".to_owned(),
        routing: Some("r".to_owned()),
        source: json!({ "n": n }),
    };
    write(&case.engine, "dst", vec![document(json!(1))]).unwrap();
    let error = write(&case.engine, "dst", vec![document(json!("x"))]).unwrap_err();
    assert!(
        error.starts_with("indexing into [dst] failed: failed to parse field [n]"),
        "{error}"
    );
    write(&case.engine, "none", Vec::new()).unwrap();
}
