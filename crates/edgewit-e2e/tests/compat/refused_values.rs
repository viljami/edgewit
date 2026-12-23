//! Why a document is refused: the `caused_by` of its error, as OpenSearch 3.10.1 has it (ADR 0205), and the forms of a
//! `geo_point`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-point/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name};

/// The error's types and reasons, down to its last cause, or its first for a `geo_point`: the next is one of OpenSearch's
/// own code. The place in the request is left out: only OpenSearch has it.
fn causes(error: &Value) -> Vec<String> {
    let mut shown = Vec::new();
    let mut next = Some(error);
    while let Some(cause) = next {
        let reason = cause["reason"].as_str().unwrap_or_default();
        let reason = reason.split("\n at ").next().unwrap_or_default();
        let reason = reason.split_once("START_OBJECT at ").map_or_else(
            || reason.to_owned(),
            |(before, _)| format!("{before}START_OBJECT"),
        );
        let line = format!("{}: {reason}", cause["type"].as_str().unwrap_or_default());
        // OpenSearch wraps some errors of its JSON parser in themselves.
        if shown.last() != Some(&line) {
            shown.push(line);
        }
        next = cause.get("caused_by");
    }
    if error["reason"]
        .as_str()
        .is_some_and(|reason| reason.ends_with("[geo_point]"))
    {
        shown.truncate(2);
    }
    shown
}

/// Every one of `values` in a field `f`: why it is refused, or what doc values and `_ignored` have of it.
async fn written(field: &Value, values: &[Value]) -> Vec<Value> {
    let index = unique_name("refused-values");
    let body =
        json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {"f": field}}});
    call("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let mut shown = Vec::new();
    for value in values {
        let document = json!({ "f": value }).to_string();
        let path = format!("/{index}/_doc/1?refresh=true");
        let (_, answer) = call("PUT", &path, Some(&document)).await;
        if let Some(error) = answer.get("error") {
            let root = error["root_cause"][0]["type"].clone();
            shown.push(json!({"value": value, "root": root, "refused": causes(error)}));
            continue;
        }
        let search = json!({"docvalue_fields": ["f"]}).to_string();
        let (_, found) = call("POST", &format!("/{index}/_search"), Some(&search)).await;
        let hit = &found["hits"]["hits"][0];
        shown.push(json!({"value": value, "has": hit["fields"]["f"], "ignored": hit["_ignored"]}));
    }
    call("DELETE", &format!("/{index}"), None).await;
    shown
}

#[rstest]
#[case::long("long")]
#[case::integer("integer")]
#[case::short("short")]
#[case::byte("byte")]
#[case::unsigned_long("unsigned_long")]
#[case::double("double")]
#[case::float("float")]
#[case::half_float("half_float")]
#[case::scaled_float("scaled_float")]
#[case::date("date")]
#[case::date_nanos("date_nanos")]
#[case::boolean("boolean")]
#[case::ip("ip")]
#[tokio::test]
async fn why_a_value_is_refused(#[case] kind: &str) {
    let mut field = json!({ "type": kind });
    if kind == "scaled_float" {
        field["scaling_factor"] = 10.into();
    }
    let values = [
        json!("x"),
        json!("1.5x"),
        json!("10.0.0.256"),
        json!(true),
        json!({"a": 1}),
        json!([1, "x"]),
        json!("1e400"),
        json!("99999999999999999999"),
        json!("70000"),
        json!("300"),
        json!(3_000_000_000_000_u64),
        json!(70000),
        json!(300),
        json!(-1),
        json!("-1"),
        json!(1.5),
        json!("2020-13-01"),
    ];
    let shown = written(&field, &values).await;
    // What is taken is tested with each type.
    let refused: Vec<Value> = shown
        .into_iter()
        .filter(|shown| shown.get("refused").is_some())
        .collect();
    insta::with_settings!({snapshot_suffix => kind}, { assert_json_snapshot!(refused) });
}

#[rstest]
#[case::strict("strict", json!({}))]
#[case::lenient("lenient", json!({"ignore_malformed": true}))]
#[case::altitude("altitude", json!({"ignore_z_value": true}))]
#[tokio::test]
async fn geo_point_forms(#[case] name: &str, #[case] mut field: Value) {
    field["type"] = "geo_point".into();
    let values = [
        json!("1,2"),
        json!(" 1 , 2 "),
        json!("1,2,3"),
        json!("1,2,3,4"),
        json!("a,b"),
        json!("1,b"),
        json!("91,2"),
        json!("1,181"),
        json!("POINT(2 1)"),
        json!("point (2 1 3)"),
        json!("POINT(2)"),
        json!("POINT(2 91)"),
        json!("POINT(a b)"),
        json!("LINESTRING(1 2,3 4)"),
        json!("u10"),
        json!("U10"),
        json!("u1a"),
        json!("uä"),
        json!(""),
        json!("s01mtw037ms0"),
        json!("s01mtw037ms0abc"),
        json!([1, 2]),
        json!([1, 2, 3]),
        json!([null]),
        json!([[1, 2], null]),
        json!(["u10", "1,2"]),
        json!({"geohash": "u10"}),
        json!({"geohash": "U10"}),
        json!({"geohash": 5}),
        json!({"lat": 1, "lon": 2}),
        json!({"lat": 1}),
        json!({"lat": 1, "lon": null}),
        json!({"lat": "x", "lon": 1}),
        json!({"lat": 1, "lon": 2, "z": 3}),
        json!({"type": "Point", "coordinates": [2, 1, 5]}),
        json!({"type": "Point", "coordinates": [2]}),
        json!({"type": "Point"}),
        json!({"type": "LineString", "coordinates": [2, 1]}),
        json!(true),
        json!(5),
    ];
    let shown = written(&field, &values).await;
    insta::with_settings!({snapshot_suffix => name}, { assert_json_snapshot!(shown) });
}
