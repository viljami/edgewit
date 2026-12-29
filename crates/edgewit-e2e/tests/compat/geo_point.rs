//! `geo_point` fields with `geo_bounding_box` and `geo_distance`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-point/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Five Nordic cities, each point written in another of OpenSearch's forms.
async fn cities() -> String {
    let name = unique_name("geo");
    let body = json!({"mappings": {"properties": {"loc": {"type": "geo_point"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = [
        r#"{"index":{"_id":"hel"}}"#,
        r#"{"loc":{"lat":60.1699,"lon":24.9384}}"#,
        r#"{"index":{"_id":"tku"}}"#,
        r#"{"loc":"60.4518,22.2666"}"#,
        r#"{"index":{"_id":"sto"}}"#,
        r#"{"loc":[18.0686,59.3293]}"#,
        r#"{"index":{"_id":"osl"}}"#,
        r#"{"loc":"POINT (10.7522 59.9139)"}"#,
        r#"{"index":{"_id":"gh"}}"#,
        r#"{"loc":"u6sce"}"#,
        "",
    ]
    .join("\n");
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

fn ids(answer: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::corners(json!({"geo_bounding_box": {"loc": {
    "top_left": {"lat": 61, "lon": 20}, "bottom_right": {"lat": 60, "lon": 26},
}}}), &["hel", "tku"])]
#[case::sides(json!({"geo_bounding_box": {"loc": {"top": 61, "left": 20, "bottom": 60, "right": 26}}}), &["hel", "tku"])]
#[case::distance(json!({"geo_distance": {"distance": "200km", "loc": {"lat": 60.17, "lon": 24.94}}}), &["hel", "tku"])]
#[case::distance_text_point(json!({"geo_distance": {"distance": "200km", "loc": "60.17,24.94"}}), &["hel", "tku"])]
#[case::a_number_in_a_unit(json!({"geo_distance": {"distance": 200, "unit": "km", "loc": "60.17,24.94"}}), &["hel", "tku"])]
#[case::a_text_in_a_unit(json!({"geo_distance": {"unit": "km", "distance": "200", "loc": "60.17,24.94"}}), &["hel", "tku"])]
#[case::a_unit_given_last(json!({"geo_distance": {"loc": "60.17,24.94", "distance": 200, "unit": "km"}}), &["hel", "tku"])]
#[case::its_own_unit(json!({"geo_distance": {"distance": "200000m", "unit": "km", "loc": "60.17,24.94"}}), &["hel", "tku"])]
#[case::its_halves(json!({"geo_distance": {"distance": "200km", "loc.lat": 60.17, "loc.lon": "24.94"}}), &["hel", "tku"])]
#[case::a_number_is_a_geohash(json!({"geo_distance": {"distance": "10km", "loc": 3}}), &[])]
#[case::wide_filter(
    json!({"bool": {"filter": {"geo_distance": {"distance": "1000km", "loc": [24.94, 60.17]}}}}),
    &["gh", "hel", "osl", "sto", "tku"]
)]
#[case::exists(json!({"exists": {"field": "loc"}}), &["gh", "hel", "osl", "sto", "tku"])]
#[tokio::test]
async fn a_geo_query_finds_the_points_inside(#[case] query: Value, #[case] expected: &[&str]) {
    let name = cities().await;

    let answer = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(&json!({"query": query, "_source": false}).to_string()),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(ids(&answer), expected, "{answer}");
}

#[tokio::test]
async fn points_show_as_geojson_count_and_have_caps() {
    let name = cities().await;

    let shown = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"_source":false,"fields":["loc"],"query":{"ids":{"values":["sto"]}}}"#),
    )
    .await;
    let counted = ok(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"size":0,"aggs":{"a":{"value_count":{"field":"loc"}}}}"#),
    )
    .await;
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=loc"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        shown["hits"]["hits"][0]["fields"]["loc"],
        json!([{"coordinates": [18.0686, 59.3293], "type": "Point"}])
    );
    assert_eq!(counted["aggregations"]["a"]["value"], 5, "{counted}");
    assert_eq!(
        caps["fields"]["loc"],
        json!({"geo_point": {"type": "geo_point", "searchable": true, "aggregatable": true}})
    );
}

#[rstest]
#[case::term(
    r#"{"query":{"term":{"loc":"60,24"}}}"#,
    "Geometry fields do not support exact searching, use dedicated geometry queries instead: [loc]"
)]
#[case::range(
    r#"{"query":{"range":{"loc":{"gte":1}}}}"#,
    "failed to create query: Field [loc] of type [geo_point] does not support range queries"
)]
#[case::sort(
    r#"{"sort":["loc"]}"#,
    "can't sort on geo_point field without using specific sorting feature, like geo_distance"
)]
#[case::terms_agg(
    r#"{"size":0,"aggs":{"a":{"terms":{"field":"loc"}}}}"#,
    "Field [loc] of type [geo_point] is not supported for aggregation [terms]"
)]
#[case::half_a_centre(
    r#"{"query":{"geo_distance":{"distance":"1km","loc.lat":60}}}"#,
    "couldn't validate latitude/ longitude values"
)]
#[tokio::test]
async fn a_search_refuses_what_opensearch_refuses(#[case] body: &str, #[case] cause: &str) {
    let name = cities().await;

    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["type"], "search_phase_execution_exception",
        "{answer}"
    );
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"], cause,
        "{answer}"
    );
}

/// A box needs an inside; one whose left side is east of its right one goes around the antimeridian.
#[rstest]
#[case::flat(json!({"top": 2, "bottom": 2, "left": 1, "right": 3}), "top cannot be the same as bottom: 2.0 == 2.0")]
#[case::thin(json!({"top_left": [2, 3.5], "bottom_right": [2, 1]}), "left cannot be the same as right: 2.0 == 2.0")]
#[case::a_point(json!({"top_left": [2, 2], "bottom_right": [2, 2]}), "top cannot be the same as bottom: 2.0 == 2.0")]
#[case::upside_down(json!({"top_left": [1, 1], "bottom_right": [3, 2.5]}), "top is below bottom corner: 1.0 vs. 2.5")]
#[tokio::test]
async fn a_box_without_an_inside_is_refused(#[case] sides: Value, #[case] reason: &str) {
    let name = cities().await;
    let body = json!({"query": {"geo_bounding_box": {"loc": sides}}}).to_string();

    let answer = refused("POST", &format!("/{name}/_search"), Some(&body)).await;

    delete_index_quietly(&name).await;
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(answer, expected);
}

#[rstest]
#[case::no_number(json!({"distance": "1km", "loc.lat": "x"}), "number_format_exception", "For input string: \"x\"")]
#[case::two_centres(json!({"distance": "1km", "a.lon": 1, "b": "1,2"}), "parsing_exception",
    "failed to parse [geo_distance] query. unexpected field [b]")]
#[tokio::test]
async fn a_centre_that_cannot_be_read_is_refused(
    #[case] circle: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let query = json!({"query": {"geo_distance": circle}}).to_string();
    let answer = refused("POST", "/_search", Some(&query)).await;
    assert_eq!(answer, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn an_unknown_parameter_is_refused() {
    let name = cities().await;

    let (status, answer) = call(
        "POST",
        &format!("/{name}/_search"),
        Some(r#"{"query":{"geo_distance":{"distance":"200km","loc":{"lat":60.17,"lon":24.94},"foo":1}}}"#),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["reason"], "failed to parse [geo_distance] query. unexpected field [foo]",
        "{answer}"
    );
}

#[rstest]
#[case::geohash(
    r#"{"loc":"nope"}"#,
    "parse_exception",
    "unsupported symbol [o] in geohash [nope]"
)]
#[case::latitude(
    r#"{"loc":{"lat":95,"lon":0}}"#,
    "mapper_parsing_exception",
    "failed to parse field [loc] of type [geo_point]"
)]
#[tokio::test]
async fn a_bad_point_is_refused(#[case] document: &str, #[case] root: &str, #[case] reason: &str) {
    let name = cities().await;

    let (status, answer) = call("PUT", &format!("/{name}/_doc/bad"), Some(document)).await;
    let top = refused("PUT", &format!("/{name}/_doc/bad"), Some(document)).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["root_cause"][0]["type"], root, "{answer}");
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"], reason,
        "{answer}"
    );
    assert_eq!(
        top,
        (
            400,
            "mapper_parsing_exception".to_owned(),
            "failed to parse field [loc] of type [geo_point]".to_owned()
        )
    );
}

#[rstest]
#[case::geohash(json!({"geohash": "u6sce"}))]
#[case::geojson(json!({"type": "Point", "coordinates": [18.07, 59.33]}))]
#[tokio::test]
async fn an_object_that_names_its_form(#[case] point: Value) {
    let name = unique_name("geo");
    let body = json!({"mappings": {"properties": {"loc": {"type": "geo_point"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let doc = json!({"loc": point}).to_string();
    let (status, answer) = call("PUT", &format!("/{name}/_doc/1?refresh=true"), Some(&doc)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let near = json!({"query": {"geo_distance": {"distance": "5km", "loc": "59.33,18.07"}}});

    let answer = ok("POST", &format!("/{name}/_search"), Some(&near.to_string())).await;

    assert_eq!(ids(&answer), ["1"]);
    delete_index_quietly(&name).await;
}

/// A geohash stands for the south-west corner of its cell, and as a corner of a box for that corner.
#[tokio::test]
async fn a_geohash_is_a_corner_of_its_cell() {
    let name = unique_name("geo");
    let body = json!({"mappings": {"properties": {"loc": {"type": "geo_point"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let (south, west) = (60.161_132_812_5, 24.916_992_187_5);
    let points = [
        ("text", json!("ud9wr")),
        ("object", json!({"geohash": "ud9wr"})),
        ("corner", json!([west, south])),
        ("inside", json!([24.93, 60.17])),
        ("outside", json!([24.9, 60.17])),
    ];
    for (id, point) in points {
        let doc = json!({"loc": point}).to_string();
        let (status, answer) = call(
            "PUT",
            &format!("/{name}/_doc/{id}?refresh=true"),
            Some(&doc),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let near = |point: Value| json!({"geo_distance": {"distance": "10m", "loc": point}});
    let within = |one: &str, other: &str| json!({"geo_bounding_box": {"loc": {one: "ud9wr", other: "ud9wr"}}});
    let at_corner = ["corner", "object", "text"].as_slice();
    let in_cell = ["corner", "inside", "object", "text"].as_slice();

    for (query, expected) in [
        (near(json!([west, south])), at_corner),
        (near(json!("ud9wr")), at_corner),
        (near(json!({"geohash": "ud9wr"})), at_corner),
        (within("top_left", "bottom_right"), in_cell),
        (within("top_right", "bottom_left"), in_cell),
    ] {
        let body = json!({"query": query}).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        assert_eq!(ids(&answer), expected, "{query}: {answer}");
    }
    delete_index_quietly(&name).await;
}
