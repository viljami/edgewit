//! `geo_shape` and `geo_polygon` queries as OpenSearch 3.10.1 answers them (ADR 0199).
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geoshape/>
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geopolygon/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::delete_index_quietly,
    shapes::{found, index},
};

const RELATIONS: [&str; 4] = ["intersects", "disjoint", "within", "contains"];

/// Shapes of each kind in and around the square from 0 to 10 degrees, and across the date line.
fn documents() -> Vec<(&'static str, Value)> {
    [
        ("point", json!("POINT (1 2)")),
        ("point_away", json!("POINT (30 30)")),
        ("point_edge", json!("POINT (180 0)")),
        ("points", json!("MULTIPOINT (3 3, 50 50)")),
        ("line", json!("LINESTRING (2 7, 7 8)")),
        ("line_through", json!("LINESTRING (-5 4, 15 6)")),
        ("line_date", json!("LINESTRING (175 1, -175 3)")),
        ("area", json!("POLYGON ((1 1, 4 1, 4 4, 1 4, 1 1))")),
        ("area_over", json!("POLYGON ((-8 -9, 21 -9, 21 22, -8 22, -8 -9))")),
        (
            "ring",
            json!("POLYGON ((-8 -9, 21 -9, 21 22, -8 22, -8 -9), (-1 -1, -1 11, 11 11, 11 -1, -1 -1))"),
        ),
        ("area_date", json!({"type": "polygon", "coordinates": [[[175, -3], [-176, -4], [-174, 5], [174, 6], [175, -3]]]})),
        ("areas", json!("MULTIPOLYGON (((6 1, 8 1, 8 3, 6 1)), ((40 40, 42 40, 42 42, 40 40)))")),
        ("box", json!("BBOX (4.5, 5.5, 5.5, 4.5)")),
        ("box_date", json!("BBOX (178, -178, 2, -2)")),
        ("mixed", json!("GEOMETRYCOLLECTION (POINT (9 9), LINESTRING (60 60, 61 62))")),
        ("list", json!(["POINT (9 1)"])),
    ]
    .map(|(id, shape)| (id, json!({"s": shape, "flat": shape})))
    .into_iter()
    .chain([
        ("p_in", json!({"p": [1, 2]})),
        ("p_out", json!({"p": [30, 30]})),
        ("p_both", json!({"p": [[3, 3], [50, 50]]})),
        ("p_date", json!({"p": [179, 1]})),
        ("empty", json!({})),
    ])
    .collect()
}

async fn world() -> String {
    let properties = json!({
        "s": {"type": "geo_shape"},
        "flat": {"type": "geo_shape", "doc_values": false},
        "p": {"type": "geo_point"},
        "k": {"type": "keyword"},
    });
    index(properties, documents()).await
}

fn shape_query(field: &str, shape: &Value, relation: &str) -> Value {
    json!({"geo_shape": {field: {"shape": shape, "relation": relation}}})
}

#[rstest]
#[case::point("point", json!("POINT (3 3)"))]
#[case::points("points", json!("MULTIPOINT (1 2, 30 30)"))]
#[case::line("line", json!("LINESTRING (0 0, 9 9)"))]
#[case::lines("lines", json!("MULTILINESTRING ((0 0, 9 9), (29 30, 31 30))"))]
#[case::square("square", json!("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0))"))]
#[case::hole("hole", json!("POLYGON ((0 0, 10 0, 10 10, 0 10, 0 0), (0.5 0.5, 0.5 4.4, 4.4 4.4, 4.4 0.5, 0.5 0.5))"))]
#[case::areas("areas", json!("MULTIPOLYGON (((0 0, 5 0, 5 5, 0 5, 0 0)), ((29 29, 31 29, 31 31, 29 31, 29 29)))"))]
#[case::small("small", json!("POLYGON ((2 2, 3 2, 3 3, 2 2))"))]
#[case::rectangle("rectangle", json!({"type": "envelope", "coordinates": [[0, 10], [10, 0]]}))]
#[case::rectangle_date("rectangle_date", json!({"type": "envelope", "coordinates": [[170, 10], [-170, -10]]}))]
#[case::area_date("area_date", json!({"type": "polygon", "coordinates": [[[177, -1], [-177, -1], [-177, 1], [177, 1], [177, -1]]]}))]
#[case::circle("circle", json!({"type": "circle", "coordinates": [3, 3], "radius": "300km"}))]
#[case::mixed("mixed", json!("GEOMETRYCOLLECTION (POINT (30 30), BBOX (0, 5, 5, 0))"))]
#[tokio::test]
async fn relations_of_shapes(#[case] name: &str, #[case] shape: Value) {
    let index = world().await;
    let mut shown = Vec::new();
    for relation in RELATIONS {
        for field in ["s", "flat", "p"] {
            let answer = found(&index, &shape_query(field, &shape, relation)).await;
            let answer = answer.replace(&index, "{index}");
            shown.push(format!("{field} {relation}: {answer}"));
        }
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(format!("relations_of_shapes@{name}"), shown);
}

async fn answers(queries: &[Value]) -> Vec<Value> {
    let index = world().await;
    let mut shown = Vec::new();
    for query in queries {
        let query = query.to_string().replace("{index}", &index);
        let query: Value = serde_json::from_str(&query).unwrap();
        let answer = found(&index, &query).await.replace(&index, "{index}");
        let query = query.to_string().replace(&index, "{index}");
        shown.push(json!([query, answer]));
    }
    delete_index_quietly(&index).await;
    shown
}

#[tokio::test]
async fn parameters_of_geo_shape() {
    let square = json!({"type": "envelope", "coordinates": [[0, 10], [10, 0]]});
    let shown = answers(&[
        json!({"geo_shape": {"s": {"shape": square}}}),
        json!({"geo_shape": {"s": {"shape": square, "relation": "WITHIN"}}}),
        json!({"geo_shape": {"s": {"shape": square}, "boost": 3}}),
        json!({"geo_shape": {"p": {"shape": square}, "boost": 3}}),
        json!({"geo_shape": {"p": {"shape": square}}}),
        json!({"constant_score": {"filter": {"geo_shape": {"s": {"shape": square}}}, "boost": 2}}),
        json!({"bool": {"must_not": {"geo_shape": {"s": {"shape": square}}}}}),
        json!({"geo_shape": {"s": {"shape": square, "relation": "near"}}}),
        json!({"geo_shape": {"s": {}}}),
        json!({"geo_shape": {}}),
        json!({"geo_shape": {"s": {"relation": "within"}}}),
        json!({"geo_shape": {"s": {"shape": square, "foo": 1}}}),
        json!({"geo_shape": {"s": {"shape": square}, "foo": 1}}),
        json!({"geo_shape": {"s": {"shape": square}, "p": {"shape": square}}}),
        json!({"geo_shape": {"none": {"shape": square}}}),
        json!({"geo_shape": {"none": {"shape": square}, "ignore_unmapped": true}}),
        json!({"geo_shape": {"k": {"shape": square}}}),
        json!({"geo_shape": {"s": {"shape": {"type": "foo", "coordinates": [1, 2]}}}}),
        json!({"geo_shape": {"s": {"shape": "POINT (a b)"}}}),
        json!({"geo_shape": {"s": {"shape": "POINT EMPTY"}}}),
        json!({"geo_shape": {"s": {"shape": square, "strategy": "x"}}}),
        json!({"geo_shape": "x"}),
        json!({"geo_shape": {"s": "x"}}),
        json!({"geo_distance": {"s": [3, 3], "distance": "300km"}}),
        json!({"geo_bounding_box": {"s": {"top_left": [0, 10], "bottom_right": [10, 0]}}}),
        json!({"geo_bounding_box": {"s": {"top_left": [170, 10], "bottom_right": [-170, 0]}}}),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_shape_comes_from_a_document() {
    let of = |more: Value| {
        let mut place = json!({"index": "{index}", "id": "area_over", "path": "s"});
        for (name, value) in more.as_object().unwrap() {
            place[name] = value.clone();
        }
        json!({"geo_shape": {"s": {"indexed_shape": place, "relation": "within"}}})
    };
    let mut both = of(json!({"id": "none"}));
    both["geo_shape"]["s"]["shape"] = json!("BBOX (0, 5, 5, 0)");
    let shown = answers(&[
        of(json!({})),
        json!({"bool": {"filter": [of(json!({})), of(json!({"id": "box"}))]}}),
        json!({"geo_shape": {"p": {"indexed_shape": {"index": "{index}", "id": "area", "path": "s"}}}}),
        both,
        of(json!({"id": "none"})),
        of(json!({"path": "none"})),
        of(json!({"index": "no-such-index"})),
        of(json!({"id": "empty"})),
        json!({"geo_shape": {"s": {"indexed_shape": {"index": "{index}"}}}}),
        json!({"geo_shape": {"s": {"indexed_shape": {"index": ["{index}"]}}}}),
        json!({"geo_shape": {"s": {"indexed_shape": {"id": "area_over"}}}}),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn points_in_a_polygon() {
    let square = json!([[0, 0], [0, 10], [10, 10], [10, 0]]);
    let of = |points: Value| json!({"geo_polygon": {"p": {"points": points}}});
    let far = json!([[0, 0], [0, 10], [190, 10]]);
    let shown = answers(&[
        of(square.clone()),
        of(json!([[0, 0], [0, 10], [10, 10], [10, 0], [0, 0]])),
        of(json!(["0,0", {"lat": 10, "lon": 0}, "10,10", "s"])),
        of(json!([[0, 0], [10, 10], [10, 0], [0, 10]])),
        json!({"geo_polygon": {"p": {"points": square}, "boost": 4, "_name": "q"}}),
        of(json!([[0, 0], [0, 10]])),
        of(json!([[0, 0], [0, 10], [0, 0]])),
        of(json!([])),
        of(json!(["x", [0, 0], [1, 1]])),
        of(json!([[0, 0], [0, 95], [10, 10]])),
        of(far.clone()),
        json!({"geo_polygon": {"p": {"points": far}, "validation_method": "COERCE"}}),
        json!({"geo_polygon": {"p": {"points": far}, "validation_method": "IGNORE_MALFORMED"}}),
        json!({"geo_polygon": {"p": {"points": far}, "validation_method": "x"}}),
        json!({"geo_polygon": {"none": {"points": square}}}),
        json!({"geo_polygon": {"none": {"points": square}, "ignore_unmapped": true}}),
        json!({"geo_polygon": {"k": {"points": square}}}),
        json!({"geo_polygon": {"s": {"points": square}}}),
        json!({"geo_polygon": {"p": {"points": square}, "foo": 1}}),
        json!({"geo_polygon": {"p": {"points": square}, "foo": [1]}}),
        json!({"geo_polygon": {"p": {"foo": [1]}}}),
        json!({"geo_polygon": {"p": {"points": 1}}}),
        json!({"geo_polygon": {"p": 1}}),
        json!({"geo_polygon": {}}),
    ])
    .await;
    assert_json_snapshot!(shown);
}
