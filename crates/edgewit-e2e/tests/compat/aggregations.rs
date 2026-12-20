//! Aggregations in `_search` (spec §5 v1 list): bucket `histogram`, `date_histogram`, `range` and `terms`; metric
//! `avg`, `min`, `max`, `sum`, `stats`, `value_count`, `percentiles` and `cardinality`; and nesting.
//! <https://docs.opensearch.org/3.10/aggregations/>
//!
//! Every transcript but the last runs on the same ten documents, written in one bulk with `?refresh=true`, with
//! `size: 0` unless hits matter, and redacts `took`.

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {
            "dynamic": "strict",
            "properties": {
                "k": {"type": "keyword"},
                "n": {"type": "long"},
                "i": {"type": "integer"},
                "price": {"type": "double"},
                "ratio": {"type": "float"},
                "at": {"type": "date"},
                "day": {"type": "date", "format": "epoch_second"},
                "flag": {"type": "boolean"},
                "tags": {"type": "keyword"}
            }
        }
    })
}

const DOCUMENTS: [&str; 10] = [
    r#"{"k":"a","n":1,"i":10,"price":1.5,"ratio":0.1,"at":"2026-01-01T00:00:00Z","day":1767225600,"flag":true,"tags":["x","y"]}"#,
    r#"{"k":"b","n":2,"i":20,"price":2.5,"ratio":0.2,"at":"2026-01-01T13:30:00Z","day":1767225600,"flag":false,"tags":["y"]}"#,
    r#"{"k":"a","n":3,"i":30,"price":10,"ratio":1.5,"at":"2026-01-03T08:00:00Z","day":1767398400,"flag":true}"#,
    r#"{"k":"c","n":-4,"price":7.25,"at":"2025-12-31T23:59:59.999Z","day":1767139200,"tags":[]}"#,
    r#"{"k":"b","n":5,"i":-5,"price":0.1,"flag":false,"tags":["z","x"]}"#,
    r#"{"n":6,"at":1767312000000,"price":100}"#,
    r#"{"k":"A","price":-1,"tags":"z","at":"2026-02-15T12:00:00Z","day":1771113600}"#,
    r#"{"k":"a","n":7,"i":7,"ratio":2.25,"at":"2026-03-01T00:00:00Z","day":1772323200,"flag":true}"#,
    r#"{"k":"d","n":7,"price":3.3,"at":"2026-01-02T23:00:00Z","flag":false,"tags":["y"]}"#,
    "{}",
];

/// A transcript on a fresh index holding [`DOCUMENTS`] with ids `1` to `10`, searchable.
async fn searchable(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut body = String::new();
    for (n, doc) in DOCUMENTS.iter().enumerate() {
        writeln!(body, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &body).await;
    t
}

/// `POST /{index}/_search` with `size: 0` and each aggregation set in turn.
async fn aggregate_each(t: &mut Transcript, aggs: &[Value]) {
    for aggs in aggs {
        let body = json!({"size": 0, "aggs": aggs});
        t.send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
    }
}

#[tokio::test]
async fn aggregations_compute_metrics() {
    let mut t = searchable("aggs-metrics").await;
    let mut aggs = Vec::new();
    for field in ["n", "i", "price", "ratio", "at", "day", "flag"] {
        aggs.push(json!({
            "avg": {"avg": {"field": field}},
            "min": {"min": {"field": field}},
            "max": {"max": {"field": field}},
            "sum": {"sum": {"field": field}},
            "stats": {"stats": {"field": field}},
            "count": {"value_count": {"field": field}}
        }));
    }
    aggs.push(json!({
        "count": {"value_count": {"field": "k"}},
        "tags": {"value_count": {"field": "tags"}},
        "unmapped": {"avg": {"field": "nope"}},
        "unmapped_stats": {"stats": {"field": "nope"}},
        "missing": {"sum": {"field": "i", "missing": 100}}
    }));
    aggregate_each(&mut t, &aggs).await;
    let none = json!({
        "size": 0,
        "query": {"term": {"k": "zzz"}},
        "aggs": {
            "avg": {"avg": {"field": "n"}},
            "min": {"min": {"field": "n"}},
            "max": {"max": {"field": "at"}},
            "sum": {"sum": {"field": "n"}},
            "stats": {"stats": {"field": "n"}},
            "count": {"value_count": {"field": "n"}},
            "pct": {"percentiles": {"field": "n"}},
            "card": {"cardinality": {"field": "n"}}
        }
    });
    t.send("POST", "/{index}/_search", Some(&none.to_string()))
        .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_estimate_percentiles_and_cardinality() {
    let mut t = searchable("aggs-percentiles").await;
    aggregate_each(
        &mut t,
        &[
            json!({"p": {"percentiles": {"field": "n"}}}),
            json!({"p": {"percentiles": {"field": "price", "percents": [10, 50, 99.9]}}}),
            json!({"p": {"percentiles": {"field": "price", "percents": [50], "keyed": false}}}),
            json!({"p": {"percentiles": {"field": "at", "percents": [50]}}}),
            json!({"p": {"percentiles": {"field": "ratio"}}}),
            json!({
                "k": {"cardinality": {"field": "k"}},
                "n": {"cardinality": {"field": "n"}},
                "tags": {"cardinality": {"field": "tags"}},
                "at": {"cardinality": {"field": "at"}},
                "flag": {"cardinality": {"field": "flag"}},
                "price": {"cardinality": {"field": "price"}},
                "nope": {"cardinality": {"field": "nope"}}
            }),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_bucket_by_terms() {
    let mut t = searchable("aggs-terms").await;
    aggregate_each(
        &mut t,
        &[
            json!({"t": {"terms": {"field": "k"}}}),
            json!({"t": {"terms": {"field": "k", "size": 2}}}),
            json!({"t": {"terms": {"field": "k", "order": {"_key": "asc"}}}}),
            json!({"t": {"terms": {"field": "k", "order": {"_count": "asc"}}}}),
            json!({"t": {"terms": {"field": "k", "min_doc_count": 2}}}),
            json!({"t": {"terms": {"field": "k", "missing": "none"}}}),
            json!({"t": {"terms": {"field": "tags"}}}),
            json!({"t": {"terms": {"field": "n"}}}),
            json!({"t": {"terms": {"field": "price", "size": 3}}}),
            json!({"t": {"terms": {"field": "ratio", "size": 2}}}),
            json!({"t": {"terms": {"field": "flag"}}}),
            json!({"t": {"terms": {"field": "at", "size": 2}}}),
            json!({"t": {"terms": {"field": "day", "size": 2}}}),
            json!({"t": {"terms": {"field": "nope"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_bucket_by_histogram_and_range() {
    let mut t = searchable("aggs-histogram").await;
    aggregate_each(
        &mut t,
        &[
            json!({"h": {"histogram": {"field": "n", "interval": 2}}}),
            json!({"h": {"histogram": {"field": "price", "interval": 2.5, "min_doc_count": 1}}}),
            json!({"h": {"histogram": {"field": "n", "interval": 5, "offset": 1}}}),
            json!({"h": {"histogram": {"field": "n", "interval": 5, "extended_bounds": {"min": -10, "max": 20}}}}),
            json!({"h": {"histogram": {"field": "n", "interval": 4, "keyed": true}}}),
            json!({"h": {"histogram": {"field": "ratio", "interval": 1}}}),
            json!({"r": {"range": {"field": "n", "ranges": [{"to": 2}, {"from": 2, "to": 6}, {"from": 6}]}}}),
            json!({"r": {"range": {"field": "price", "ranges": [{"key": "cheap", "to": 2.5}, {"from": 2.5}], "keyed": true}}}),
            json!({"r": {"range": {"field": "at", "ranges": [{"to": "2026-01-02"}, {"from": "2026-01-02"}]}}}),
            json!({"r": {"range": {"field": "n", "ranges": [{"from": 1, "to": 3}, {"from": 0, "to": 10}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_bucket_by_date_histogram() {
    let mut t = searchable("aggs-dates").await;
    aggregate_each(
        &mut t,
        &[
            json!({"d": {"date_histogram": {"field": "at", "calendar_interval": "day"}}}),
            json!({"d": {"date_histogram": {"field": "at", "calendar_interval": "1M"}}}),
            json!({"d": {"date_histogram": {"field": "at", "calendar_interval": "week"}}}),
            json!({"d": {"date_histogram": {"field": "at", "fixed_interval": "12h", "min_doc_count": 1}}}),
            json!({"d": {"date_histogram": {"field": "at", "calendar_interval": "month", "format": "yyyy-MM"}}}),
            json!({"d": {"date_histogram": {"field": "day", "calendar_interval": "day", "min_doc_count": 1}}}),
            json!({"d": {"date_histogram": {"field": "at", "fixed_interval": "1d", "min_doc_count": 0,
                "extended_bounds": {"min": "2025-12-30", "max": "2026-01-04"}}}}),
            json!({"d": {"date_histogram": {"field": "at", "calendar_interval": "year", "keyed": true}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_nest_and_follow_the_query() {
    let mut t = searchable("aggs-nested").await;
    let bodies = [
        json!({"size": 0, "aggs": {"k": {"terms": {"field": "k"}, "aggs": {
            "avg_n": {"avg": {"field": "n"}},
            "prices": {"stats": {"field": "price"}}
        }}}}),
        json!({"size": 0, "aggs": {"k": {"terms": {"field": "k", "order": {"avg_n": "desc"}}, "aggs": {
            "avg_n": {"avg": {"field": "n"}}
        }}}}),
        json!({"size": 0, "aggs": {"d": {"date_histogram": {"field": "at", "calendar_interval": "month"}, "aggs": {
            "k": {"terms": {"field": "k", "size": 1}, "aggs": {"max": {"max": {"field": "price"}}}}
        }}}}),
        json!({"size": 0, "aggs": {"r": {"range": {"field": "n", "ranges": [{"to": 3}, {"from": 3}]}, "aggs": {
            "h": {"histogram": {"field": "price", "interval": 5}}
        }}}}),
        json!({"size": 0, "query": {"term": {"flag": true}}, "aggs": {"sum": {"sum": {"field": "n"}}}}),
        json!({"size": 2, "sort": ["_doc"], "aggregations": {"t": {"terms": {"field": "flag"}}}}),
        json!({"size": 0, "aggs": {
            "a": {"max": {"field": "n"}},
            "b": {"terms": {"field": "k", "size": 1}}
        }}),
    ];
    for body in bodies {
        t.send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
    }
    t.send(
        "POST",
        "/{index}/_count",
        Some(r#"{"aggs":{"a":{"max":{"field":"n"}}}}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn aggregations_refuse_bad_requests() {
    let mut t = searchable("aggs-bad").await;
    let bodies = [
        r#"{"aggs":{"a":{"nope":{"field":"n"}}}}"#,
        r#"{"aggs":{"a":{"avg":{}}}}"#,
        r#"{"aggs":{"a":{"avg":{"field":"n","x":1}}}}"#,
        r#"{"aggs":{"a":{"avg":{"field":"k"}}}}"#,
        r#"{"aggs":{"a":{"sum":{"field":"tags"}}}}"#,
        r#"{"aggs":{"a":{"histogram":{"field":"n"}}}}"#,
        r#"{"aggs":{"a":{"histogram":{"field":"n","interval":0}}}}"#,
        r#"{"aggs":{"a":{"histogram":{"field":"k","interval":1}}}}"#,
        r#"{"aggs":{"a":{"date_histogram":{"field":"at"}}}}"#,
        r#"{"aggs":{"a":{"date_histogram":{"field":"at","calendar_interval":"3d"}}}}"#,
        r#"{"aggs":{"a":{"date_histogram":{"field":"at","fixed_interval":"1M"}}}}"#,
        r#"{"aggs":{"a":{"date_histogram":{"field":"n","calendar_interval":"day"}}}}"#,
        r#"{"aggs":{"a":{"range":{"field":"n"}}}}"#,
        r#"{"aggs":{"a":{"terms":{"field":"k","size":0}}}}"#,
        r#"{"aggs":{"a":{"terms":{"field":"k","order":{"nope":"asc"}}}}}"#,
        r#"{"aggs":{"a":{"avg":{"field":"n"},"max":{"field":"n"}}}}"#,
        r#"{"aggs":{"a":{"avg":{"field":"n"},"aggs":{"b":{"max":{"field":"n"}}}}}}"#,
        r#"{"aggs":{"a b":{"avg":{"field":"n"}}}}"#,
        r#"{"aggs":{"a":{"percentiles":{"field":"n","percents":[101]}}}}"#,
        r#"{"aggs":{"a":{"terms":{"field":"k"}}},"aggregations":{"b":{"terms":{"field":"k"}}}}"#,
        r#"{"aggs":[]}"#,
    ];
    for body in bodies {
        t.send("POST", "/{index}/_search", Some(body)).await;
    }
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// Two hundred documents, so a percentile sketch merges values instead of keeping each one.
#[tokio::test]
async fn aggregations_summarize_many_values() {
    let mut t = Transcript::create("aggs-many", &mapping()).await;
    let mut body = String::new();
    for n in 0..200_i64 {
        let value = (n * 37) % 211 - 50;
        let price = f64::from(i32::try_from(n % 17).unwrap()) * 1.25;
        writeln!(
            body,
            "{{\"index\":{{}}}}\n{{\"n\":{value},\"price\":{price},\"k\":\"k{}\"}}",
            n % 23
        )
        .unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &body).await;
    aggregate_each(
        &mut t,
        &[
            json!({"p": {"percentiles": {"field": "n"}}, "q": {"percentiles": {"field": "price", "percents": [5, 50, 95]}}}),
            json!({"c": {"cardinality": {"field": "n"}}, "d": {"cardinality": {"field": "k"}}, "s": {"stats": {"field": "price"}}}),
            json!({"t": {"terms": {"field": "k", "size": 3}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// A keyword or ip value repeated inside one document counts once: OpenSearch reads them from sorted-set doc values,
/// which hold each value of a document once. Numbers keep their repeats.
#[tokio::test]
async fn aggregations_count_a_repeated_keyword_once() {
    let mapping = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "tags": {"type": "keyword"}, "ip": {"type": "ip"}, "n": {"type": "long"}
        }}
    });
    let mut t = Transcript::create("aggs-repeats", &mapping).await;
    let body = concat!(
        "{\"index\":{\"_id\":\"1\"}}\n",
        "{\"tags\":[\"b\",\"a\",\"b\",\"a\"],\"ip\":[\"10.0.0.2\",\"10.0.0.1\",\"10.0.0.2\"],\"n\":[3,3]}\n",
        "{\"index\":{\"_id\":\"2\"}}\n",
        "{\"tags\":[\"c\",\"c\"],\"n\":1}\n",
        "{\"index\":{\"_id\":\"3\"}}\n",
        "{\"n\":2}\n",
    );
    t.setup("POST", "/{index}/_bulk?refresh=true", body).await;
    let counts = json!({"size": 0, "aggs": {
        "tags": {"value_count": {"field": "tags"}},
        "ip": {"value_count": {"field": "ip"}},
        "n": {"value_count": {"field": "n"}},
        "card": {"cardinality": {"field": "tags"}}
    }});
    let counts = t
        .send("POST", "/{index}/_search", Some(&counts.to_string()))
        .await;
    assert_eq!(counts["aggregations"]["tags"]["value"], 3);
    assert_eq!(counts["aggregations"]["ip"]["value"], 2);
    assert_eq!(counts["aggregations"]["n"]["value"], 4);
    aggregate_each(
        &mut t,
        &[
            json!({"t": {"terms": {"field": "tags", "missing": "c"}}}),
            json!({"t": {"terms": {"field": "ip"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// A `missing` value that the field cannot read fails the search, the way OpenSearch parses it for the field's type.
/// A long field reads it as a double: `1e3` is the long 1000, and `1.5` turns the buckets' keys into doubles.
#[tokio::test]
async fn aggregations_refuse_a_missing_value_the_field_cannot_read() {
    let mut t = searchable("aggs-missing").await;
    aggregate_each(
        &mut t,
        &[
            json!({"t": {"terms": {"field": "n", "missing": "none"}}}),
            json!({"a": {"avg": {"field": "n", "missing": "x"}}}),
            json!({"a": {"avg": {"field": "price", "missing": "x"}}}),
            json!({"t": {"terms": {"field": "at", "missing": "x"}}}),
            json!({"t": {"terms": {"field": "flag", "missing": "x"}}}),
            json!({"t": {"terms": {"field": "flag", "missing": "TRUE"}}}),
            json!({"t": {"terms": {"field": "n", "missing": true}}}),
            json!({"t": {"terms": {"field": "n", "missing": "1.5", "size": 3}}}),
            json!({"t": {"terms": {"field": "n", "missing": "1e3", "size": 3}}}),
        ],
    )
    .await;
    let steps = t.finish().await;
    for step in &steps.as_array().unwrap()[..7] {
        assert_eq!(step["status"], 400, "{}", step["request"]);
    }
    assert_json_snapshot!(steps, { "[].body.took" => "[took]" });
}
