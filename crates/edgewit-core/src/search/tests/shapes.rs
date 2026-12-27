//! `geo_shape` fields and the queries on them (ADR 0199), over segments, updates and objects. The compat tests
//! (`geo_shape_query.rs`, `generated_shapes.rs`) compare the answers with OpenSearch's.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{
    mapping::Mappings,
    search::{count, query},
};

#[fixture]
fn shapes() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "s": {"type": "geo_shape"},
        "many": {"type": "geo_shape", "doc_values": false},
        "lax": {"type": "geo_shape", "ignore_malformed": true},
        "also": {"type": "alias", "path": "s"},
        "p": {"type": "geo_point"},
        "n": {"type": "nested", "properties": {"s": {"type": "geo_shape"}}},
        "o": {"properties": {"s": {"type": "geo_shape"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let point = |x: i32| json!(format!("POINT ({x} 0)"));
    for id in 1..=3 {
        let source = json!({
            "s": point(id),
            "many": [point(id), point(id + 10)],
            "lax": if id == 2 { json!("x y") } else { point(id) },
            "p": [id, 0],
            "n": [{"s": point(id)}, {"s": point(id + 10)}],
            "o": {"s": point(id)},
        });
        items.put(&id.to_string(), &source);
        if id == 2 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.put("4", &json!({}));
    items.engine.refresh("items").unwrap();
    items
}

fn found(items: &Items, query: &Value) -> Vec<String> {
    let mut ids = items.ids(&json!({ "query": query }));
    ids.sort();
    ids
}

/// A box from the longitude `west` to `east`.
fn around(field: &str, west: f64, east: f64, relation: &str) -> Value {
    let shape = json!({"type": "envelope", "coordinates": [[west, 1], [east, -1]]});
    json!({"geo_shape": {field: {"shape": shape, "relation": relation}}})
}

#[rstest]
#[case::field("s", 1.5, 3.5, &["2", "3"])]
#[case::alias("also", 1.5, 3.5, &["2", "3"])]
#[case::in_an_object("o.s", 0.0, 1.5, &["1"])]
#[case::either_of_two("many", 11.5, 13.5, &["2", "3"])]
#[case::one_malformed("lax", 0.0, 9.0, &["1", "3"])]
#[case::the_first_of_two("many", 0.5, 1.5, &["1"])]
#[case::point("p", 1.5, 3.5, &["2", "3"])]
#[case::none("s", 20.0, 30.0, &[])]
fn shapes_are_found(
    shapes: Items,
    #[case] field: &str,
    #[case] west: f64,
    #[case] east: f64,
    #[case] expected: &[&str],
) {
    let query = around(field, west, east, "intersects");
    assert_eq!(found(&shapes, &query), expected);
}

#[rstest]
#[case::within("s", "within", &["1", "2", "3"])]
#[case::both_within("many", "within", &["1", "2"])]
#[case::disjoint("s", "disjoint", &[])]
#[case::contains("s", "contains", &[])]
fn each_shape_of_a_document_counts(
    shapes: Items,
    #[case] field: &str,
    #[case] relation: &str,
    #[case] expected: &[&str],
) {
    let shape = json!({"type": "envelope", "coordinates": [[0, 1], [12.5, -1]]});
    let query = json!({"geo_shape": {field: {"shape": shape, "relation": relation}}});
    assert_eq!(found(&shapes, &query), expected);
}

#[rstest]
#[case::shape(json!({"type": "envelope", "coordinates": [[0, 1], [12.5, -1]]}), &["1", "2", "3"])]
#[case::far_objects(json!({"type": "envelope", "coordinates": [[11.5, 1], [12.5, -1]]}), &["2"])]
fn each_object_of_a_nested_field_has_its_own(
    shapes: Items,
    #[case] shape: Value,
    #[case] expected: &[&str],
) {
    let inner = json!({"geo_shape": {"n.s": {"shape": shape}}});
    let query = json!({"nested": {"path": "n", "query": inner}});
    assert_eq!(found(&shapes, &query), expected);
}

#[rstest]
fn an_update_and_a_deletion_are_seen(shapes: Items) {
    shapes.put("1", &json!({"s": "POINT (50 0)"}));
    shapes.engine.refresh("items").unwrap();
    assert_eq!(
        found(&shapes, &around("s", 0.0, 9.0, "intersects")),
        ["2", "3"]
    );
    assert_eq!(
        found(&shapes, &around("s", 49.0, 51.0, "intersects")),
        ["1"]
    );
    let query = json_query(&around("s", 0.0, 90.0, "within"));
    assert_eq!(count(&shapes.targets(), &query).unwrap(), 3);
}

fn json_query(query: &Value) -> query::Query {
    query::parse(&crate::json_tree::parse(&query.to_string()).unwrap()).unwrap()
}

#[rstest]
#[case::distance(json!({"geo_distance": {"s": [2, 0], "distance": "120km"}}), &["1", "2", "3"])]
#[case::short_distance(json!({"geo_distance": {"s": [2, 0], "distance": "100km"}}), &["2"])]
#[case::rectangle(json!({"geo_bounding_box": {"s": {"top_left": [1.5, 1], "bottom_right": [9, -1]}}}), &["2", "3"])]
#[case::over_the_antimeridian(json!({"geo_bounding_box": {"s": {"top_left": [170, 1], "bottom_right": [1.5, -1]}}}), &["1"])]
#[case::polygon(json!({"geo_polygon": {"p": {"points": [[1.5, -1], [1.5, 1], [9, 1], [9, -1]]}}}), &["2", "3"])]
#[case::polygon_with_parameters(
    json!({"geo_polygon": {"p": {"points": [[1.5, -1], [1.5, 1], [9, 1], [9, -1]]}, "boost": 2, "_name": "n", "validation_method": "strict"}}),
    &["2", "3"]
)]
#[case::polygon_out_of_range(
    json!({"geo_polygon": {"p": {"points": [[361.5, -1], [361.5, 1], [369, 1], [369, -1]]}, "validation_method": "COERCE"}}),
    &["2", "3"]
)]
#[case::polygon_unmapped(json!({"geo_polygon": {"zz": {"points": [[1, 1], [2, 1], [2, 2]]}, "ignore_unmapped": true}}), &[])]
#[case::strategy(json!({"geo_shape": {"s": {"shape": "POINT (1 0)", "strategy": "recursive"}, "_name": "n"}}), &["1"])]
#[case::disjoint(around("s", 20.0, 30.0, "disjoint"), &["1", "2", "3"])]
#[case::with_another_query(
    json!({"bool": {"filter": [{"ids": {"values": ["1", "3", "4"]}}, around("s", 1.5, 9.0, "intersects")]}}),
    &["3"]
)]
#[case::points_in_each_of_several(
    json!({"geo_shape": {"p": {"shape": "GEOMETRYCOLLECTION (BBOX (0, 2.5, 1, -1), BBOX (1.5, 9, 1, -1))"}}}),
    &["2"]
)]
#[case::exists(json!({"exists": {"field": "s"}}), &["1", "2", "3"])]
#[case::exists_malformed(json!({"exists": {"field": "lax"}}), &["1", "3"])]
#[case::unmapped(json!({"geo_shape": {"zz": {"shape": "POINT (1 0)"}, "ignore_unmapped": true}}), &[])]
fn other_queries_reach_shapes(shapes: Items, #[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(found(&shapes, &query), expected);
}

#[rstest]
#[case::no_boost(json!({"geo_shape": {"s": {"shape": "POINT (1 0)"}}}), 0.0)]
#[case::boost(json!({"geo_shape": {"s": {"shape": "POINT (1 0)"}, "boost": 3}}), 3.0)]
#[case::point(json!({"geo_shape": {"p": {"shape": "BBOX (0.5, 1.5, 1, -1)"}, "boost": 3}}), 3.0)]
#[case::polygon(json!({"geo_polygon": {"p": {"points": ["-1,0", "1,0", "0,1.5"]}}}), 1.0)]
fn a_match_scores_its_boost(shapes: Items, #[case] query: Value, #[case] score: f64) {
    let found = shapes.search(&json!({ "query": query })).unwrap();
    assert_eq!(found.max_score, Some(json!(score)));
}

#[rstest]
#[case::doc_values(json!({"docvalue_fields": ["s"]}), "Field [s] of type [geo_shape] is not supported in [docvalue_fields] by Edgewit")]
#[case::distinct(
    json!({"aggs": {"a": {"cardinality": {"field": "s"}}}}),
    "Field [s] of type [geo_shape] is not supported for aggregation [cardinality]"
)]
fn what_opensearch_shows_and_edgewit_does_not_is_refused(
    shapes: Items,
    #[case] body: Value,
    #[case] reason: &str,
) {
    let error = shapes.search(&body).unwrap_err();
    let cause = error.detail.and_then(|detail| detail.cause);
    assert_eq!(cause.map_or(error.reason, |cause| cause.reason), reason);
}

#[rstest]
#[case::unmapped(json!({"geo_shape": {"zz": {"shape": "POINT (1 0)"}}}), "failed to find type for field [zz]")]
#[case::line_within(
    json!({"geo_shape": {"s": {"shape": "LINESTRING (1 0, 2 0)", "relation": "within"}}}),
    "failed to create query: LatLonShapeQuery does not support WITHIN queries with line geometries"
)]
#[case::point_of_points(json!({"geo_shape": {"p": {"shape": "POINT (1 0)"}}}), "Field [p] does not support point queries")]
#[case::points_of_points(json!({"geo_shape": {"p": {"shape": "MULTIPOINT (1 0)"}}}), "Field [p] does not support multipoint queries")]
#[case::line_of_points(json!({"geo_shape": {"p": {"shape": "LINESTRING (1 0, 2 0)"}}}), "Field [p] does not support linestring queries")]
#[case::lines_of_points(
    json!({"geo_shape": {"p": {"shape": "MULTILINESTRING ((1 0, 2 0))"}}}),
    "Field [p] does not support multilinestring queries"
)]
#[case::flat_shape(
    json!({"xy_shape": {"s": {"shape": "POINT (1 0)"}}}),
    "Field [s] is of unsupported type [geo_shape] for [xy_shape] query"
)]
#[case::flat_point(
    json!({"xy_shape": {"p": {"shape": "BBOX (0, 1, 1, 0)"}}}),
    "Field [p] is of unsupported type [geo_point] for [xy_shape] query"
)]
#[case::polygon_unmapped(
    json!({"geo_polygon": {"zz": {"points": [[1, 1], [2, 1], [2, 2]]}}}),
    "failed to find geo_point field [zz]"
)]
fn a_query_that_the_field_does_not_take_is_refused(
    shapes: Items,
    #[case] query: Value,
    #[case] reason: &str,
) {
    let error = shapes.search(&json!({ "query": query })).unwrap_err();
    let cause = error.detail.and_then(|detail| detail.cause);
    assert_eq!(cause.map_or(error.reason, |cause| cause.reason), reason);
}

#[rstest]
#[case::average("avg", json!({"field": "s"}), "Field [s] of type [geo_shape] is not supported for aggregation [avg]")]
#[case::terms("terms", json!({"field": "s"}), "Field [s] of type [geo_shape] is not supported for aggregation [terms]")]
#[case::value(
    "weighted_avg",
    json!({"value": {"field": "s"}, "weight": {"field": "p"}}),
    "Expected numeric type on field [s], but got [geo_shape]"
)]
fn an_aggregation_of_values_is_refused(
    shapes: Items,
    #[case] kind: &str,
    #[case] params: Value,
    #[case] reason: &str,
) {
    let error = shapes
        .search(&json!({"aggs": {"a": {kind: params}}}))
        .unwrap_err();
    let cause = error.detail.and_then(|detail| detail.cause);
    assert_eq!(cause.map_or(error.reason, |cause| cause.reason), reason);
}

#[rstest]
fn a_match_is_explained_and_shown(shapes: Items) {
    let body = json!({
        "query": {"geo_shape": {"s": {"shape": "POINT (1 0)"}, "boost": 3}}, "explain": true, "fields": ["s"], "_source": false
    });
    let found = serde_json::to_value(shapes.search(&body).unwrap().hits).unwrap();
    let hit = &found[0];
    let point = json!({"type": "Point", "coordinates": [1.0, 0.0]});
    assert_eq!(hit["fields"], json!({"s": [point]}), "{hit}");
}
