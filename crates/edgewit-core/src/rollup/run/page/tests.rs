use rstest::rstest;
use serde_json::{Value, json};

use super::{Reads, body, document, whole};
use crate::rollup::Job;

const SOURCE: Reads = Reads { rolled_up: false };
const ROLLED_UP: Reads = Reads { rolled_up: true };

fn job(more: &Value) -> Job {
    let mut job = json!({
        "source_index": "a", "target_index": "b", "description": "d", "page_size": 10,
        "schedule": {"interval": {"period": 1, "unit": "Days", "start_time": 0}},
        "dimensions": [
            {"date_histogram": {"source_field": "t", "calendar_interval": "1M", "timezone": "Europe/Helsinki"}},
            {"terms": {"source_field": "s", "target_field": "s2"}},
            {"histogram": {"source_field": "v", "interval": 5}}
        ],
        "metrics": [{"source_field": "v[x]", "metrics": [{"avg": {}}, {"max": {}}, {"value_count": {}}]}]
    });
    for (name, value) in more.as_object().unwrap() {
        job[name] = value.clone();
    }
    Job::parse("j", json!({ "rollup": job }).to_string().as_bytes(), 0).unwrap()
}

#[test]
fn a_page_is_a_composite_of_the_dimensions() {
    let after = json!({"s2.terms": "a"});
    let page = body(&job(&json!({})), SOURCE, Some((5, 9)), 7, Some(&after));
    assert_eq!(
        page,
        json!({
            "size": 0, "track_total_hits": false,
            "query": {"range": {"t": {"gte": 5, "lt": 9, "format": "epoch_millis"}}},
            "aggs": {"pages": {
                "composite": {"size": 7, "after": after, "sources": [
                    {"t.date_histogram": {"date_histogram": {
                        "field": "t", "missing_bucket": true, "calendar_interval": "1M", "time_zone": "Europe/Helsinki"
                    }}},
                    {"s2.terms": {"terms": {"field": "s", "missing_bucket": true}}},
                    {"v.histogram": {"histogram": {"field": "v", "missing_bucket": true, "interval": 5.0}}}
                ]},
                "aggs": {
                    "v_x_.avg.sum": {"sum": {"field": "v[x]"}},
                    "v_x_.avg.value_count": {"value_count": {"field": "v[x]"}},
                    "v_x_.max": {"max": {"field": "v[x]"}},
                    "v_x_.value_count": {"value_count": {"field": "v[x]"}}
                }
            }}
        })
    );
}

/// The counts of an earlier job are summed, and its fields have the names of its target.
#[test]
fn a_page_of_a_rollup_index_adds_up_its_documents() {
    let page = body(&job(&json!({})), ROLLED_UP, None, 7, None);
    assert_eq!(page.get("query"), None);
    let pages = &page["aggs"]["pages"];
    assert_eq!(
        pages["composite"]["sources"][1]["s2.terms"]["terms"]["field"],
        "s.terms"
    );
    assert_eq!(
        pages["aggs"],
        json!({
            "count": {"sum": {"field": "rollup._doc_count"}},
            "v_x_.avg.sum": {"sum": {"field": "v[x].avg.sum"}},
            "v_x_.avg.value_count": {"sum": {"field": "v[x].avg.value_count"}},
            "v_x_.max": {"max": {"field": "v[x].max"}},
            "v_x_.value_count": {"sum": {"field": "v[x].value_count"}}
        })
    );
}

/// The sketch is asked for under a name that tells the aggregation to show it.
#[test]
fn distinct_values_are_kept_as_a_sketch() {
    let job = job(&json!({"metrics": [
        {"source_field": "v", "metrics": [{"cardinality": {"precision_threshold": 100}}]}
    ]}));
    let name = "\u{0}sketch of v.hll";
    for (reads, field) in [(SOURCE, "v"), (ROLLED_UP, "v.hll")] {
        let page = body(&job, reads, None, 7, None);
        assert_eq!(
            page["aggs"]["pages"]["aggs"][name],
            json!({"cardinality": {"field": field, "precision_threshold": 100}})
        );
    }
    let bucket = json!({"key": {}, "doc_count": 1, name: {"value": "BAABAAAAAg=="}});
    let (made, _) = document(&job, SOURCE, &bucket);
    assert_eq!(made.source["v.hll"], "BAABAAAAAg==");
}

#[test]
fn a_page_without_metrics_has_no_aggregations() {
    let page = body(&job(&json!({"metrics": []})), SOURCE, None, 7, None);
    assert_eq!(page["aggs"]["pages"].get("aggs"), None);
}

#[test]
fn a_bucket_becomes_a_document() {
    let bucket = json!({
        "key": {"t.date_histogram": 5, "s2.terms": "a", "v.histogram": null}, "doc_count": 3,
        "count": {"value": 40.0},
        "v_x_.avg.sum": {"value": 6.5}, "v_x_.avg.value_count": {"value": 2},
        "v_x_.max": {"value": null}, "v_x_.value_count": {"value": 2}
    });
    let job = job(&json!({}));
    let (made, count) = document(&job, SOURCE, &bucket);
    assert_eq!(count, 3);
    assert_eq!(
        made.source,
        json!({
            "t.date_histogram": 5, "s2.terms": "a", "v.histogram": null,
            "v[x].avg.sum": 6.5, "v[x].avg.value_count": 2, "v[x].max": null, "v[x].value_count": 2,
            "rollup._id": "j", "rollup._doc_count": 3, "rollup._schema_version": 31
        })
    );
    assert_eq!(made.routing, None);
    let (again, count) = document(&job, ROLLED_UP, &bucket);
    assert_eq!((&again.id, count), (&made.id, 40), "the same bucket");
    let mut other = bucket;
    other["key"]["s2.terms"] = json!("b");
    assert_ne!(document(&job, SOURCE, &other).0.id, made.id);
}

/// Ids stay what they were in every release, or a job would write its documents twice.
#[test]
fn ids_are_the_hash_of_the_keys() {
    let bucket = json!({"key": {"t.date_histogram": 5}, "doc_count": 1});
    let job = job(&json!({"metrics": []}));
    // FNV-1a of `{"t.date_histogram":5}`.
    assert_eq!(document(&job, SOURCE, &bucket).0.id, "j#6f822676ab464bb9");
}

#[rstest]
#[case(json!("a"), Some("a"))]
#[case(json!(5), Some("5"))]
#[case(json!(true), Some("true"))]
#[case(json!(null), None)]
fn the_routing_field_routes(#[case] key: Value, #[case] routing: Option<&str>) {
    let job = job(&json!({"routing_field": "s"}));
    let bucket = json!({"key": {"t.date_histogram": 5, "s2.terms": key}, "doc_count": 1});
    let (made, _) = document(&job, SOURCE, &bucket);
    assert_eq!(made.routing.as_deref(), routing);
}

#[test]
fn a_count_is_whole() {
    assert_eq!(whole(&json!(3.0)), 3);
    assert_eq!(whole(&json!(1e15)), 1_000_000_000_000_000);
    assert_eq!(whole(&Value::Null), 0);
}
