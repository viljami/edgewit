//! `geo_shape` fields as OpenSearch 3.10.1 maps and reads them (ADR 0199).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-shape/>
//!
//! What Edgewit refuses and OpenSearch takes, such as `tree` and `precision`, is in the tests of `edgewit-core`.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    shapes::{found, index, refusal},
};

/// An outer edge, counterclockwise.
fn square() -> Value {
    json!([[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]])
}

fn shape(kind: &str, coordinates: &Value) -> Value {
    json!({"type": kind, "coordinates": coordinates})
}

/// The answer to each of `documents` in the field `s`, by its id.
async fn written(properties: Value, documents: &[(&str, Value)]) -> (String, Vec<String>) {
    let name = index(properties, [("none", json!({}))]).await;
    let mut shown = Vec::new();
    for (id, value) in documents {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&json!({"s": value}).to_string())).await;
        shown.push(format!("{id}: {status} {}", refusal(&answer)));
    }
    (name, shown)
}

#[tokio::test]
async fn parameters_are_shown_as_given() {
    let mut shown = Vec::new();
    for field in [
        json!({"type": "geo_shape"}),
        json!({"type": "geo_shape", "orientation": "left"}),
        json!({"type": "geo_shape", "orientation": "clockwise"}),
        json!({"type": "geo_shape", "orientation": "CCW"}),
        json!({"type": "geo_shape", "coerce": "false", "ignore_malformed": true}),
        json!({"type": "geo_shape", "ignore_z_value": false, "doc_values": false}),
        json!({"type": "geo_shape", "index": false, "store": true}),
    ] {
        let name = unique_name("shapes");
        let body = json!({"mappings": {"properties": {"s": field}}}).to_string();
        ok("PUT", &format!("/{name}"), Some(&body)).await;
        let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
        shown.push(json!([
            field,
            mapping[&name]["mappings"]["properties"]["s"]
        ]));
        delete_index_quietly(&name).await;
    }
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_changed_parameter_is_taken_or_refused() {
    let properties = json!({"s": {"type": "geo_shape", "coerce": true, "orientation": "left"}});
    let name = index(properties, [("1", json!({}))]).await;
    let mut shown = Vec::new();
    for field in [
        json!({"type": "geo_shape"}),
        json!({"type": "geo_shape", "orientation": "right"}),
        json!({"type": "geo_shape", "ignore_malformed": true}),
        json!({"type": "geo_shape", "doc_values": false}),
        json!({"type": "geo_shape", "store": true}),
        json!({"type": "keyword"}),
        json!({"type": "geo_point"}),
    ] {
        let body = json!({"properties": {"s": field}}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
        let mapping = &mapping[&name]["mappings"]["properties"]["s"];
        shown.push(json!([
            field,
            format!("{status} {}", refusal(&answer)),
            mapping
        ]));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(shown);
}

fn geojson() -> Vec<(&'static str, Value)> {
    let hole = json!([[2, 2], [2, 4], [4, 4], [4, 2], [2, 2]]);
    let mut turned = shape("polygon", &json!([square()]));
    turned["orientation"] = json!("left");
    vec![
        ("point", shape("Point", &json!([1, 2]))),
        ("high", shape("point", &json!([1, 2, 3]))),
        ("far_point", shape("point", &json!([181, 2]))),
        ("no_points", shape("multipoint", &json!([]))),
        ("line", shape("linestring", &json!([[1, 2], [3, 4]]))),
        ("short_line", shape("linestring", &json!([[1, 2]]))),
        ("still_line", shape("linestring", &json!([[1, 2], [1, 2]]))),
        ("area", shape("polygon", &json!([square()]))),
        ("hole", shape("polygon", &json!([square(), hole]))),
        ("turned", turned),
        (
            "open",
            shape("polygon", &json!([[[0, 0], [10, 0], [10, 10]]])),
        ),
        ("few", shape("polygon", &json!([[[0, 0], [1, 1], [0, 0]]]))),
        (
            "flat",
            shape("polygon", &json!([[[0, 0], [5, 0], [10, 0], [0, 0]]])),
        ),
        (
            "bow",
            shape(
                "polygon",
                &json!([[[0, 0], [10, 10], [10, 0], [0, 12], [0, 0]]]),
            ),
        ),
        (
            "hole_outside",
            shape(
                "polygon",
                &json!([square(), [[20, 20], [20, 21], [21, 21], [20, 20]]]),
            ),
        ),
        (
            "hole_across",
            shape(
                "polygon",
                &json!([square(), [[5, 5], [5, 15], [8, 15], [5, 5]]]),
            ),
        ),
        (
            "spike",
            shape(
                "polygon",
                &json!([[[0, 0], [10, 0], [15, 0], [10, 0], [10, 10], [0, 0]]]),
            ),
        ),
        (
            "beyond",
            shape(
                "polygon",
                &json!([[[170, 0], [190, 0], [190, 10], [170, 10], [170, 0]]]),
            ),
        ),
        ("box", shape("envelope", &json!([[0, 10], [10, 0]]))),
        ("box_upside", shape("envelope", &json!([[0, 0], [10, 10]]))),
        (
            "box_across",
            shape("envelope", &json!([[170, 10], [-170, 0]])),
        ),
        ("box_corner", shape("envelope", &json!([[0, 10]]))),
        (
            "circle",
            json!({"type": "circle", "coordinates": [1, 2], "radius": "10km"}),
        ),
        (
            "several",
            json!({"type": "geometrycollection", "geometries": [
            shape("point", &json!([1, 2])), shape("linestring", &json!([[1, 2], [3, 4]]))]}),
        ),
        ("none_of", json!({"type": "geometrycollection"})),
        (
            "radius",
            json!({"type": "point", "coordinates": [1, 2], "radius": "1m"}),
        ),
        ("no_type", json!({"coordinates": [1, 2]})),
        ("no_kind", shape("foo", &json!([1, 2]))),
        ("no_places", json!({"type": "point"})),
        (
            "more",
            json!({"type": "point", "coordinates": [1, 2], "foo": {"a": [1]}}),
        ),
        ("null", json!(null)),
        ("number", json!(5)),
        (
            "list",
            json!([
                shape("point", &json!([1, 2])),
                shape("point", &json!([3, 4]))
            ]),
        ),
        ("empty", json!({})),
    ]
}

fn wkt() -> Vec<(&'static str, Value)> {
    [
        ("point", "POINT (1 2)"),
        ("small", "point(1 2)"),
        ("high", "POINT (1 2 3)"),
        ("nothing", "POINT EMPTY"),
        ("one", "POINT (1)"),
        ("bare", "POINT 1 2"),
        ("unknown", "FOO (1 2)"),
        ("behind", "POINT (1 2) x"),
        ("words", "POINT (a b)"),
        ("cut", "POINT (1 2"),
        ("line", "LINESTRING (1 2, 3 4)"),
        ("short", "LINESTRING (1 2)"),
        ("area", "POLYGON ((0 0, 10 0, 10 10, 0 0))"),
        ("open", "POLYGON ((0 0, 10 0, 10 10))"),
        ("ring", "LINEARRING (0 0, 10 0, 10 10, 0 0)"),
        ("points", "MULTIPOINT (1 2, 3 4)"),
        ("points_each", "MULTIPOINT ((1 2), (3 4))"),
        ("lines", "MULTILINESTRING ((1 2, 3 4), (5 6, 7 8))"),
        (
            "areas",
            "MULTIPOLYGON (((0 0, 10 0, 10 10, 0 0)), ((20 20, 21 20, 21 21, 20 20)))",
        ),
        ("box", "BBOX (0, 10, 10, 0)"),
        ("envelope", "ENVELOPE (0, 10, 10, 0)"),
        (
            "several",
            "GEOMETRYCOLLECTION (POINT (1 2), LINESTRING (1 2, 3 4))",
        ),
        ("circle", "CIRCLE (1 2 100)"),
        ("comma", "POINT (1,2)"),
        ("far", "POINT (200 2)"),
        ("not_wkt", "1,2"),
        ("empty_text", ""),
    ]
    .map(|(id, text)| (id, json!(text)))
    .to_vec()
}

#[rstest]
#[case::geojson("geojson", geojson())]
#[case::wkt("wkt", wkt())]
#[tokio::test]
async fn shapes_are_taken_or_refused(#[case] form: &str, #[case] documents: Vec<(&str, Value)>) {
    let (name, shown) = written(json!({"s": {"type": "geo_shape"}}), &documents).await;
    let exists = found(&name, &json!({"exists": {"field": "s"}})).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(
        format!("shapes_are_taken_or_refused@{form}"),
        json!({"written": shown, "exists": exists})
    );
}

#[rstest]
#[case::coerce(json!({"type": "geo_shape", "coerce": true}))]
#[case::no_height(json!({"type": "geo_shape", "ignore_z_value": false}))]
#[case::ignore_malformed(json!({"type": "geo_shape", "ignore_malformed": true}))]
#[tokio::test]
async fn parameters_change_what_is_taken(#[case] field: Value) {
    let documents = [
        (
            "open",
            shape("polygon", &json!([[[0, 0], [10, 0], [10, 10]]])),
        ),
        ("open_wkt", json!("POLYGON ((0 0, 10 0, 10 10))")),
        ("high", shape("point", &json!([1, 2, 3]))),
        ("high_wkt", json!("POINT (1 2 3)")),
        (
            "bow",
            shape(
                "polygon",
                &json!([[[0, 0], [10, 10], [10, 0], [0, 12], [0, 0]]]),
            ),
        ),
        ("number", json!(5)),
        ("words", json!("POINT (a b)")),
    ];
    let (name, shown) = written(json!({"s": field}), &documents).await;
    let exists = found(&name, &json!({"exists": {"field": "s"}})).await;
    let ignored = found(&name, &json!({"exists": {"field": "_ignored"}})).await;
    delete_index_quietly(&name).await;
    let suffix = field
        .as_object()
        .and_then(|field| field.keys().find(|key| *key != "type").cloned())
        .unwrap_or_default();
    assert_json_snapshot!(
        format!("parameters_change_what_is_taken@{suffix}"),
        json!({"written": shown, "exists": exists, "ignored": ignored})
    );
}

#[tokio::test]
async fn fields_are_shown_in_either_form() {
    let area = shape("polygon", &json!([square()]));
    let documents = [
        ("area", json!({"s": area})),
        ("box", json!({"s": "BBOX (0, 10, 10, 0)"})),
        ("high", json!({"s": "POINT (1 2 3)"})),
        ("list", json!({"s": ["POINT (1 2)"]})),
        (
            "several",
            json!({"s": {"type": "geometrycollection", "geometries": [
            {"type": "point", "coordinates": [1.5, 2]}, {"type": "linestring", "coordinates": [[1, 2], [3, 4]]}]}}),
        ),
    ];
    let name = index(json!({"s": {"type": "geo_shape"}}), documents).await;
    let mut shown = Vec::new();
    for field in [
        json!("s"),
        json!({"field": "s", "format": "wkt"}),
        json!({"field": "s", "format": "geojson"}),
    ] {
        let body = json!({"_source": false, "sort": "_doc", "fields": [field]}).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        for hit in answer["hits"]["hits"].as_array().unwrap() {
            shown.push(json!([field, hit["_id"], hit["fields"]["s"]]));
        }
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn other_uses_of_the_field_are_refused_or_empty() {
    let documents = [("1", json!({"s": "POINT (1 2)"})), ("2", json!({}))];
    let name = index(json!({"s": {"type": "geo_shape"}}), documents).await;
    let mut shown = Vec::new();
    for body in [
        json!({"query": {"term": {"s": "x"}}}),
        json!({"query": {"terms": {"s": ["x"]}}}),
        json!({"query": {"match": {"s": "x"}}}),
        json!({"query": {"prefix": {"s": "x"}}}),
        json!({"query": {"wildcard": {"s": "x"}}}),
        json!({"query": {"query_string": {"query": "s:x"}}}),
        json!({"query": {"range": {"s": {"gte": 1}}}}),
        json!({"sort": "s"}),
        json!({"collapse": {"field": "s"}}),
        json!({"aggs": {"a": {"terms": {"field": "s"}}}}),
        json!({"aggs": {"a": {"max": {"field": "s"}}}}),
        json!({"aggs": {"a": {"value_count": {"field": "s"}}, "b": {"missing": {"field": "s"}}}}),
    ] {
        let path = format!("/{name}/_search?_source=false");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let cause = &answer["error"]["root_cause"][0];
        let hits = &answer["hits"]["total"]["value"];
        let answer = if status == StatusCode::OK {
            json!([hits, answer["aggregations"]])
        } else {
            json!([status.as_u16(), cause["type"], cause["reason"]])
        };
        shown.push(json!([body, answer]));
    }
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=s"), None).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(json!({"searches": shown, "field_caps": caps["fields"]}));
}
