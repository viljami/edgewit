//! What an entry of `sort` takes besides `order`: `missing`, `mode`, `unmapped_type` and `numeric_type`, as OpenSearch
//! 3.10.1 answers them, and what it says of entries it cannot read.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name, transcript::Transcript};

/// Fields of every type that sorts, and three that do not.
fn body() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "n": {"type": "long"}, "i": {"type": "integer"}, "d": {"type": "double"},
            "f": {"type": "float"}, "at": {"type": "date"}, "b": {"type": "boolean"},
            "k": {"type": "keyword"}, "ip": {"type": "ip"},
            "g": {"type": "geo_point"}, "t": {"type": "text"},
            "dv": {"type": "keyword", "doc_values": false},
        }},
    })
}

async fn with_documents() -> Transcript {
    let mut t = Transcript::create("sort-parameters", &body()).await;
    let documents = [
        json!({"n": [1, 2], "i": [4, -9, 6], "d": [0.5, 2.0], "f": [0.1, 0.2], "at": ["2026-01-01", "2026-01-04"],
               "b": [true, false], "k": ["b", "x"], "ip": ["10.0.0.9", "::1"]}),
        json!({"n": [-3, -2], "i": -2, "d": [-2.75, 9.0, 1.0], "f": 16_777_217, "at": "2026-01-02", "b": true,
               "k": "B", "ip": "10.0.0.1"}),
        json!({}),
        json!({"n": [i64::MAX, 5], "i": [i32::MAX, i32::MAX, 5], "d": 1e10, "f": [-3, -2], "at": 5, "b": [true, true],
               "k": ["a", "c", "é"], "ip": "2001:db8::1"}),
        json!({"n": 4, "i": 3, "d": -0.5, "f": 0.1, "at": [1, 2], "b": false, "k": "mm", "ip": "::2"}),
    ];
    let mut bulk = String::new();
    for (id, document) in documents.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

/// The hits of an answer as `id: sort`, in order, or its errors.
fn told(answer: &Value) -> Value {
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let error = &answer["error"];
        let cause = error["failed_shards"][0]["reason"]
            .as_object()
            .or(error.as_object())
            .unwrap();
        let caused_by = &cause.get("caused_by").unwrap_or(&Value::Null)["reason"];
        return json!([answer["status"], cause["type"], cause["reason"], caused_by]);
    };
    hits.iter()
        .map(|hit| Value::from(format!("{}: {}", hit["_id"].as_str().unwrap(), hit["sort"])))
        .collect()
}

/// What each `sort` answers.
async fn sorted(sorts: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut t = with_documents().await;
    let mut answers = Vec::new();
    for sort in sorts {
        let body = json!({"sort": sort, "_source": false}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        answers.push(json!({"sort": sort, "answer": told(&answer)}));
    }
    t.finish().await;
    answers
}

/// An entry for each field in both directions, with `parameters`.
fn both_ways(fields: &[&str], parameters: &Value) -> Vec<Value> {
    let mut sorts = Vec::new();
    for field in fields {
        for order in ["asc", "desc"] {
            let mut entry = parameters.clone();
            entry["order"] = order.into();
            sorts.push(json!([{*field: entry}]));
        }
    }
    sorts
}

const NUMBERS: [&str; 6] = ["n", "i", "d", "f", "at", "b"];

#[rstest]
#[case::min("min", "sort_mode_min")]
#[case::max("max", "sort_mode_max")]
#[case::sum("sum", "sort_mode_sum")]
#[case::avg("avg", "sort_mode_avg")]
#[case::median("median", "sort_mode_median")]
#[tokio::test]
async fn mode_picks_what_several_values_sort_by(#[case] mode: &str, #[case] name: &str) {
    let mut fields = NUMBERS.to_vec();
    fields.extend(["k", "ip"]);
    let answers = sorted(both_ways(&fields, &json!({"mode": mode}))).await;
    assert_json_snapshot!(name, answers);
}

#[rstest]
#[case::long("long", "sort_numeric_type_long")]
#[case::double("double", "sort_numeric_type_double")]
#[case::date("date", "sort_numeric_type_date")]
#[tokio::test]
async fn numeric_type_reads_values_as_another_type(#[case] kind: &str, #[case] name: &str) {
    let mut fields = NUMBERS.to_vec();
    fields.extend(["k", "ip", "g", "t", "dv"]);
    let answers = sorted(both_ways(&fields, &json!({"numeric_type": kind}))).await;
    assert_json_snapshot!(name, answers);
}

#[tokio::test]
async fn numeric_type_applies_before_mode() {
    let answers = sorted([
        json!([{"d": {"numeric_type": "long", "mode": "sum"}}]),
        json!([{"i": {"numeric_type": "long", "mode": "sum"}}]),
        json!([{"i": {"numeric_type": "double", "mode": "avg"}}]),
        json!([{"n": {"numeric_type": "double", "mode": "median", "missing": 0}}]),
        json!([{"f": {"numeric_type": "double", "mode": "max", "missing": "0.1"}}]),
    ])
    .await;
    assert_json_snapshot!(answers);
}

#[rstest]
#[case::whole("sort_missing_whole", json!(3))]
#[case::negative("sort_missing_negative", json!(-1))]
#[case::fraction("sort_missing_fraction", json!(-1.5))]
#[case::large("sort_missing_large", json!(3_000_000_000_i64))]
#[case::larger("sort_missing_larger", json!(12_345_678_901_234_567_890_u64))]
#[case::largest("sort_missing_largest", json!(1e19))]
#[case::text("sort_missing_text", json!("4"))]
#[case::decimal_text("sort_missing_decimal_text", json!(" 1.5f "))]
#[case::word("sort_missing_word", json!("mm"))]
#[case::empty("sort_missing_empty", json!(""))]
#[case::not_a_number("sort_missing_not_a_number", json!("NaN"))]
#[case::boolean("sort_missing_boolean", json!(true))]
#[case::null("sort_missing_null", json!(null))]
#[case::first("sort_missing_first", json!("_first"))]
#[case::other_case("sort_missing_other_case", json!("_FIRST"))]
#[tokio::test]
async fn missing_gives_a_value(#[case] name: &str, #[case] missing: Value) {
    // OpenSearch reads the bytes of the text as an `ip`; Edgewit reads the address.
    let mut fields = NUMBERS.to_vec();
    fields.push("k");
    let answers = sorted(both_ways(&fields, &json!({"missing": missing}))).await;
    assert_json_snapshot!(name, answers);
}

#[tokio::test]
async fn unmapped_type_stands_in_for_a_field_the_index_lacks() {
    let types = [
        "long",
        "date",
        "integer",
        "short",
        "byte",
        "boolean",
        "double",
        "float",
        "keyword",
        "ip",
        "text",
        "geo_point",
        "bogus",
        "",
    ];
    let mut sorts: Vec<Value> = types
        .iter()
        .flat_map(|name| both_ways(&["nope"], &json!({"unmapped_type": name})))
        .collect();
    sorts.extend([
        json!([{"nope": {"mode": "avg"}}]),
        json!([{"nope": {"unmapped_type": "long", "mode": "avg", "missing": 7}}]),
        json!([{"nope": {"unmapped_type": "keyword", "mode": "avg"}}]),
        json!([{"nope": {"unmapped_type": "keyword", "missing": 1e30}}]),
        json!([{"nope": {"unmapped_type": "keyword", "numeric_type": "long"}}]),
        json!([{"nope": {"unmapped_type": "long", "numeric_type": "double"}}]),
        // The field's own type counts when it has one.
        json!([{"n": {"unmapped_type": "keyword"}}]),
    ]);
    assert_json_snapshot!(sorted(sorts).await);
}

#[tokio::test]
async fn entries_that_cannot_be_read() {
    let sorts = [
        json!({"n": {"ordr": "asc"}}),
        json!({"n": {"modes": "min"}}),
        json!({"n": {"format": "epoch_millis"}}),
        json!({"n": {"order": "up"}}),
        json!({"n": {"order": null}}),
        json!({"n": {"mode": "bogus"}}),
        json!({"n": {"mode": 3}}),
        json!({"n": {"mode": ["max"]}}),
        json!({"n": {"missing": [1]}}),
        json!({"n": {"missing": {"a": 1}}}),
        json!({"n": {"unmapped_type": null}}),
        json!({"n": {"unmapped_type": true}}),
        json!({"n": {"numeric_type": "integer"}}),
        json!({"n": {"numeric_type": ""}}),
        json!({"n": {"numeric_type": 3}}),
        json!({"n": {"numeric_type": "date_nanos"}}),
        json!({"_score": {"mode": "min"}}),
        json!({"_score": {"order": 3}}),
        json!({"_score": null}),
        json!({"_index": {"mode": "avg"}}),
        json!({"_index": {"numeric_type": "long"}}),
        json!({"_doc": {"bogus": 1}}),
        json!({"n": "up"}),
        json!({"n": null}),
        json!({"n": null, "i": "asc"}),
        json!({"n": 3}),
        json!({"n": [1]}),
        json!({"n": []}),
        json!([3]),
        json!([null]),
        json!([["n"]]),
        json!(3),
        json!(null),
    ];
    assert_json_snapshot!(sorted(sorts).await);
}

#[tokio::test]
async fn entries_that_mean_less_than_they_say() {
    let sorts = [
        json!({"n": "asc", "i": "desc"}),
        json!({"i": {"order": "desc"}, "n": {"order": "asc"}}),
        json!([{}, "n", {}]),
        json!({}),
        json!([]),
        json!(["n", "n"]),
        json!([{"n": {"mode": "MAX", "numeric_type": "DOUBLE"}}]),
        json!([{"_doc": {"mode": "sum", "missing": 1, "numeric_type": "long"}}]),
        json!([{"_index": {"missing": 1, "unmapped_type": "long", "mode": "max"}}, "_doc"]),
    ];
    assert_json_snapshot!(sorted(sorts).await);
}

/// Pages of two, each after the last hit of the one before.
#[tokio::test]
async fn pages_go_on_after_computed_and_missing_values() {
    let mut t = with_documents().await;
    let entries = [
        json!({"f": {"mode": "avg"}}),
        json!({"f": "asc"}),
        json!({"d": {"missing": "NaN"}}),
        // On a whole-number field a page smaller than what matched is a 500 in OpenSearch.
        json!({"d": {"mode": "sum", "missing": 2}}),
        json!({"k": {"order": "desc", "missing": "c"}}),
        json!({"nope": {"unmapped_type": "double"}}),
    ];
    let mut pages = Vec::new();
    for entry in entries {
        let mut body = json!({"sort": [entry, "_doc"], "size": 2, "_source": false});
        let mut shown = Vec::new();
        loop {
            let answer = t
                .send("POST", "/{index}/_search", Some(&body.to_string()))
                .await;
            let hits = answer["hits"]["hits"]
                .as_array()
                .unwrap_or_else(|| panic!("{body} {answer}"));
            shown.push(told(&answer));
            assert!(shown.len() < 5, "{shown:?}");
            let Some(last) = hits.last() else { break };
            body["search_after"] = last["sort"].clone();
        }
        pages.push(json!({"sort": entry, "pages": shown}));
    }
    t.finish().await;
    assert_json_snapshot!(pages);
}

/// Two indices: `v` is an integer in one and a double in the other, `f` a float and a double, and each lacks a field the
/// other has.
#[tokio::test]
async fn indices_that_map_a_field_apart_sort_together() {
    let name = unique_name("sort-apart");
    let indices = [
        (
            "a",
            json!({"v": {"type": "integer"}, "f": {"type": "float"}, "k": {"type": "keyword"}, "n": {"type": "long"},
                   "ip": {"type": "ip"}}),
            json!({"v": 3, "f": 0.1, "k": "x", "n": 1, "ip": "10.0.0.1"}),
        ),
        (
            "b",
            json!({"v": {"type": "double"}, "f": {"type": "double"}}),
            json!({"v": 2.5, "f": 0.123_456_789_012}),
        ),
    ];
    for (suffix, properties, document) in indices {
        let path = format!("/{name}-{suffix}");
        let body = json!({
            "settings": {"number_of_shards": 1, "number_of_replicas": 0},
            "mappings": {"properties": properties},
        });
        let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        for (id, document) in [("1", document), ("2", json!({}))] {
            let path = format!("{path}/_doc/{suffix}{id}?refresh=true");
            let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
            assert_eq!(status, StatusCode::CREATED, "{answer}");
        }
    }
    let mut sorts = both_ways(&["v", "f"], &json!({}));
    sorts.extend(both_ways(&["v", "f"], &json!({"numeric_type": "double"})));
    sorts.extend(both_ways(&["n"], &json!({"unmapped_type": "long"})));
    sorts.extend(both_ways(&["n"], &json!({"unmapped_type": "keyword"})));
    sorts.extend(both_ways(&["k"], &json!({"unmapped_type": "keyword"})));
    sorts.extend(both_ways(
        &["ip"],
        &json!({"unmapped_type": "ip", "missing": "_first"}),
    ));
    let mut answers = Vec::new();
    for sort in sorts {
        let tied = json!([sort[0], "_index"]);
        let body = json!({"sort": tied, "_source": false}).to_string();
        let path = format!("/{name}-a,{name}-b/_search");
        let (_, answer) = call("POST", &path, Some(&body)).await;
        let told = told(&answer).to_string().replace(&name, "{name}");
        answers
            .push(json!({"sort": sort, "answer": serde_json::from_str::<Value>(&told).unwrap()}));
    }
    for suffix in ["a", "b"] {
        call("DELETE", &format!("/{name}-{suffix}"), None).await;
    }
    assert_json_snapshot!(answers);
}
