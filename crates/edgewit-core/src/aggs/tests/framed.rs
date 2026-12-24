//! What histograms and the sources of a `composite` take, what they refuse, and how (ADR 0225).

use super::{Indices, buckets::index_of, json, root, rstest};
use crate::{catalog::IndexMeta, mapping::Mappings, shard::Change};
use serde_json::Value;

/// One document with a range of each kind that a histogram may be asked for.
fn ranged() -> Indices {
    let index = index_of([]);
    let mut meta = IndexMeta::new("ranged").unwrap();
    let mapping = json!({"properties": {
        "whole": {"type": "integer_range"}, "days": {"type": "date_range"}, "nets": {"type": "ip_range"},
        "n": {"type": "integer"}, "when": {"type": "date"},
    }});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    index.engine.catalog().create(meta).unwrap();
    let (_, shard) = index.engine.index_for("ranged", "0").unwrap();
    let source = json!({
        "whole": {"gte": 3, "lte": 11}, "days": {"gte": "2026-05-04", "lte": "2026-05-05"}, "nets": "10.0.0.0/8",
        "n": 7, "when": "2026-05-04T21:30:00Z",
    });
    let source = source.to_string();
    shard.write("0", |_| Ok(Change::Index(source))).unwrap();
    index.engine.refresh("ranged").unwrap();
    index
}

/// `kind` of `field` with an interval, `more` added.
fn histogram(kind: &str, field: &str, more: &Value) -> Value {
    let interval = if kind == "histogram" {
        json!({"interval": 5})
    } else {
        json!({"calendar_interval": "day"})
    };
    let mut body = json!({ "field": field });
    for (name, value) in [&interval, more]
        .into_iter()
        .filter_map(Value::as_object)
        .flatten()
    {
        body[name] = value.clone();
    }
    json!({ kind: body })
}

#[rstest]
#[case::addresses("histogram", "nets", json!({}), "Expected numeric range type but found non-numeric range [ip_range]")]
#[case::numbers_as_dates("date_histogram", "whole", json!({}), "Expected date range type but found range type [integer_range]")]
#[case::unknown_metric(
    "histogram", "n", json!({"order": {"zz": "asc"}}),
    "The provided aggregation [zz] either does not exist, or is a pipeline aggregation and cannot be used to sort the buckets."
)]
fn what_a_histogram_cannot_do(
    #[case] kind: &str,
    #[case] field: &str,
    #[case] more: Value,
    #[case] why: &str,
) {
    let asked = json!({"x": histogram(kind, field, &more)});
    let refused = ranged().aggregate("ranged", &asked).unwrap_err();
    assert_eq!(root(&refused).reason, why);
}

#[rstest]
#[case::terms_size("terms", json!({"size": 3}), "[terms] unknown field [size]")]
#[case::terms_interval("terms", json!({"interval": 3}), "[terms] unknown field [interval]")]
#[case::terms_offset("terms", json!({"offset": 3}), "[terms] unknown field [offset]")]
#[case::histogram_offset("histogram", json!({"interval": 5, "offset": 1}), "[histogram] unknown field [offset]")]
#[case::histogram_keyed("histogram", json!({"interval": 5, "keyed": true}), "[histogram] unknown field [keyed]")]
#[case::least_count(
    "date_histogram", json!({"fixed_interval": "1h", "min_doc_count": 1}), "[date_histogram] unknown field [min_doc_count]"
)]
fn what_a_source_does_not_have(#[case] kind: &str, #[case] mut body: Value, #[case] why: &str) {
    body["field"] = json!("n");
    let asked = json!({"x": {"composite": {"sources": [{"s": {kind: body}}]}}});
    let refused = ranged().aggregate("ranged", &asked).unwrap_err();
    assert!(
        refused
            .reason
            .ends_with("[composite] failed to parse field [sources]"),
        "{}",
        refused.reason
    );
    let cause = refused
        .detail
        .and_then(|detail| detail.cause.or(detail.caused_by))
        .unwrap();
    assert!(cause.reason.contains(why), "{}", cause.reason);
}

/// A range cannot be the value of a source.
#[test]
fn a_composite_refuses_ranges() {
    let asked = json!({"x": {"composite": {"sources": [{"s": {"histogram": {"field": "whole", "interval": 5}}}]}}});
    let refused = ranged().aggregate("ranged", &asked).unwrap_err();
    assert!(
        root(&refused).reason.contains("[integer_range]"),
        "{}",
        root(&refused).reason
    );
}

#[rstest]
#[case::numbers(histogram("histogram", "whole", &json!({"keyed": true})), json!({"0.0": 1, "5.0": 1, "10.0": 1}))]
#[case::dates(
    histogram("date_histogram", "days", &json!({"keyed": true, "format": "dd.MM."})), json!({"04.05.": 1, "05.05.": 1})
)]
#[case::zone(
    histogram("date_histogram", "when", &json!({"keyed": true, "time_zone": "+03:00"})),
    json!({"2026-05-05T00:00:00.000+03:00": 1})
)]
#[case::legacy_milliseconds(
    json!({"date_histogram": {"field": "when", "interval": 1, "keyed": true}}), json!({"2026-05-04T21:30:00.000Z": 1})
)]
fn keyed_buckets_are_named(#[case] asked: Value, #[case] expected: Value) {
    let shown = ranged()
        .aggregate("ranged", &json!({ "x": asked }))
        .unwrap();
    let buckets = shown["x"]["buckets"].as_object().unwrap().iter();
    let counts: serde_json::Map<String, Value> = buckets
        .map(|(name, bucket)| (name.clone(), bucket["doc_count"].clone()))
        .collect();
    assert_eq!(Value::Object(counts), expected);
}

/// The documents that `missing` puts into a bucket are among its hits, and in no other's.
#[rstest]
#[case::numbers(json!({"histogram": {"field": "x", "interval": 5, "missing": 12}}), 10.0)]
#[case::dates(json!({"date_histogram": {"field": "when", "fixed_interval": "10ms", "missing": 25}}), 20.0)]
#[case::at_the_start(json!({"date_histogram": {"field": "when", "fixed_interval": "10ms", "missing": 20}}), 20.0)]
#[case::moved(json!({"date_histogram": {"field": "when", "fixed_interval": "10ms", "offset": 5, "missing": 25}}), 25.0)]
fn hits_of_documents_without_a_value(#[case] mut asked: Value, #[case] key: f64) {
    let index = index_of([json!({"x": 1, "when": 1}), json!({"tag": "none"})]);
    asked["aggs"] = json!({"hits": {"top_hits": {}}});
    let shown = index.aggregate("visits", &json!({ "x": asked })).unwrap();
    let buckets = shown["x"]["buckets"].as_array().unwrap().iter();
    let ids = |bucket: &Value| {
        let hits = bucket["hits"]["hits"]["hits"].as_array().unwrap().iter();
        hits.map(|hit| hit["_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let with: Vec<_> = buckets
        .filter(|bucket| ids(bucket).contains(&"1".to_owned()))
        .collect();
    assert_eq!(with.len(), 1);
    assert_eq!(with[0]["key"].as_f64(), Some(key));
}

#[rstest]
#[case::nothing(json!(0), false)]
#[case::one(json!(1), true)]
fn an_interval_lasts_a_millisecond_or_more(#[case] interval: Value, #[case] is_taken: bool) {
    let asked = json!({"x": {"date_histogram": {"field": "when", "interval": interval}}});
    assert_eq!(ranged().aggregate("ranged", &asked).is_ok(), is_taken);
}
