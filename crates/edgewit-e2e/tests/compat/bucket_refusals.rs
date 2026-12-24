//! What `ip_range`, `geo_distance`, `adjacency_matrix`, `geohash_grid`, `geotile_grid` and `rare_terms` refuse.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/index/>

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    bucket_aggs::{answers, answers_of, visits, x},
    call::call,
    filter_aggs::aggregated,
    index::{delete_index_quietly, put_index, unique_name},
};

#[tokio::test]
async fn refused_ranges_of_addresses() {
    let ip = |body| x("ip_range", body);
    let of = |range: Value| x("ip_range", json!({"field": "ip", "ranges": [range]}));
    let shown = answers([
        ("no ranges", ip(json!({"field": "ip"}))),
        ("no field", ip(json!({"ranges": [{"to": "10.0.0.5"}]}))),
        (
            "a number",
            ip(json!({"field": "n", "ranges": [{"to": "10.0.0.5"}]})),
        ),
        (
            "a keyword",
            ip(json!({"field": "tag", "ranges": [{"to": "10.0.0.5"}]})),
        ),
        ("no address", of(json!({"from": "x"}))),
        ("no prefix", of(json!({"mask": "10.0.0.0"}))),
        ("a long prefix", of(json!({"mask": "10.0.0.0/99"}))),
        ("a block of no address", of(json!({"mask": "x/8"}))),
        (
            "a prefix that is no number",
            of(json!({"mask": "10.0.0.0/x"})),
        ),
        ("an unknown bound", of(json!({"foo": "10.0.0.0/8"}))),
        ("a text for a range", of(json!("x"))),
        (
            "a text for the ranges",
            ip(json!({"field": "ip", "ranges": "x"})),
        ),
        (
            "an unknown option",
            ip(json!({"field": "ip", "ranges": [], "foo": 1})),
        ),
        (
            "a format",
            ip(json!({"field": "ip", "ranges": [], "format": "x"})),
        ),
        (
            "a missing value that is no address",
            ip(json!({"field": "ip", "ranges": [{}], "missing": "x"})),
        ),
        ("a list for the body", ip(json!([]))),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn refused_rings() {
    let near = |body| x("geo_distance", body);
    let of = |range: Value| {
        x(
            "geo_distance",
            json!({"field": "at", "origin": "60,24", "ranges": [range]}),
        )
    };
    let from = |origin: Value| {
        x(
            "geo_distance",
            json!({"field": "at", "origin": origin, "ranges": [{"to": 1}]}),
        )
    };
    let shown = answers([
        (
            "no origin",
            near(json!({"field": "at", "ranges": [{"to": 1}]})),
        ),
        (
            "no field",
            near(json!({"origin": "60,24", "ranges": [{"to": 1}]})),
        ),
        ("no ranges", near(json!({"field": "at", "origin": "60,24"}))),
        (
            "a number",
            near(json!({"field": "n", "origin": "60,24", "ranges": [{"to": 1}]})),
        ),
        (
            "a bound that is no number",
            of(json!({"from": "x", "to": "1"})),
        ),
        ("an unknown bound", of(json!({"fro": 1}))),
        ("a list for a bound", of(json!({"from": [1]}))),
        (
            "an unknown unit",
            near(json!({"field": "at", "origin": "60,24", "unit": "parsec", "ranges": []})),
        ),
        (
            "an unknown way to measure",
            near(json!({"field": "at", "origin": "60,24", "distance_type": "curve"})),
        ),
        ("a text that is no place", from(json!("x y"))),
        ("half a place", from(json!({"lat": 1}))),
        ("a place in three dimensions", from(json!([1, 2, 3]))),
        ("a number for a place", from(json!(5))),
        (
            "a format",
            near(json!({"field": "at", "origin": "60,24", "format": "0.0"})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn refused_matrices() {
    let matrix = |body| x("adjacency_matrix", body);
    let one = json!({"a": {"match_all": {}}});
    let many: Map<_, _> = (0..101)
        .map(|i| (i.to_string(), json!({"term": {"n": i}})))
        .collect();
    let shown = answers([
        ("no filters", matrix(json!({}))),
        ("empty filters", matrix(json!({"filters": {}}))),
        ("a list", matrix(json!({"filters": [one]}))),
        ("a text", matrix(json!({"filters": "x"}))),
        (
            "a text for a filter",
            matrix(json!({"filters": {"a": "x"}})),
        ),
        (
            "an unknown query",
            matrix(json!({"filters": {"a": {"foo": {}}}})),
        ),
        (
            "a number for the separator",
            matrix(json!({"filters": one, "separator": 5})),
        ),
        (
            "an unknown option",
            matrix(json!({"filters": one, "foo": 5})),
        ),
        (
            "a flag that is a text",
            matrix(json!({"filters": one, "show_only_intersecting": "x"})),
        ),
        ("too many", matrix(json!({"filters": many}))),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

async fn refused_cells(kind: &str) -> Value {
    let grid = |body| x(kind, body);
    answers([
        ("no field", grid(json!({}))),
        ("a number", grid(json!({"field": "n"}))),
        ("too coarse", grid(json!({"field": "at", "precision": -1}))),
        ("too fine", grid(json!({"field": "at", "precision": 30}))),
        (
            "no precision",
            grid(json!({"field": "at", "precision": "x"})),
        ),
        (
            "a list for a precision",
            grid(json!({"field": "at", "precision": [5]})),
        ),
        ("no buckets", grid(json!({"field": "at", "size": 0}))),
        (
            "no buckets of a shard",
            grid(json!({"field": "at", "shard_size": 0})),
        ),
        (
            "a size that is no number",
            grid(json!({"field": "at", "shard_size": "x"})),
        ),
        (
            "a text for a box",
            grid(json!({"field": "at", "bounds": "x"})),
        ),
        (
            "an unknown corner",
            grid(json!({"field": "at", "bounds": {"foo": "61,24"}})),
        ),
        ("an unknown option", grid(json!({"field": "at", "foo": 1}))),
        ("a format", grid(json!({"field": "at", "format": "x"}))),
    ])
    .await
}

#[tokio::test]
async fn refused_cells_by_geohash() {
    insta::assert_json_snapshot!(refused_cells("geohash_grid").await);
}

#[tokio::test]
async fn refused_cells_by_map_tile() {
    insta::assert_json_snapshot!(refused_cells("geotile_grid").await);
}

#[tokio::test]
async fn refused_rare_values() {
    let rare = |body| x("rare_terms", body);
    let shown = answers([
        ("no field", rare(json!({}))),
        ("fractions", rare(json!({"field": "x"}))),
        (
            "a missing value with a fraction",
            rare(json!({"field": "n", "missing": 7.5})),
        ),
        ("places", rare(json!({"field": "at"}))),
        ("texts", rare(json!({"field": "text"}))),
        (
            "a pattern on numbers",
            rare(json!({"field": "n", "include": "1"})),
        ),
        (
            "a pattern on addresses",
            rare(json!({"field": "ip", "include": "1"})),
        ),
        (
            "a pattern and a list",
            rare(json!({"field": "tag", "include": "1", "exclude": ["1"]})),
        ),
        ("none", rare(json!({"field": "n", "max_doc_count": 0}))),
        (
            "too many",
            rare(json!({"field": "n", "max_doc_count": 101})),
        ),
        (
            "a count that is no number",
            rare(json!({"field": "n", "max_doc_count": "x"})),
        ),
        (
            "a precision of nothing",
            rare(json!({"field": "n", "precision": 0})),
        ),
        ("a size", rare(json!({"field": "n", "size": 5}))),
        (
            "an order",
            rare(json!({"field": "n", "order": {"_key": "asc"}})),
        ),
    ])
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn an_index_says_how_many_filters_a_matrix_has() {
    let index = visits().await;
    let path = format!("/{index}/_settings");
    let set = |most: Value| json!({"index.max_adjacency_matrix_filters": most}).to_string();
    let (status, answer) = call("PUT", &path, Some(&set(json!(2)))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let filters = json!({"a": {"match_all": {}}, "b": {"match_all": {}}, "c": {"match_all": {}}});
    let aggs = x("adjacency_matrix", json!({"filters": filters}));
    let refused = aggregated(&index, &json!({"match_all": {}}), &aggs).await;
    let (status, too_few) = call("PUT", &path, Some(&set(json!(1)))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!([refused, too_few]);
}

/// Types that keep their values as keywords do go by their own names.
#[tokio::test]
async fn the_types_of_refused_fields() {
    let index = unique_name("types");
    let body = json!({"mappings": {"properties": {
        "path": {"type": "wildcard"}, "labels": {"type": "flat_object"}, "area": {"type": "geo_shape"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let visit =
        json!({"path": "/var", "labels": {"os": "linux"}, "area": "POINT (1 2)"}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    assert_eq!(
        call("PUT", &path, Some(&visit)).await.0,
        StatusCode::CREATED
    );
    let shown = answers_of(
        index,
        [
            (
                "addresses",
                x(
                    "ip_range",
                    json!({"field": "path", "ranges": [{"to": "10.0.0.5"}]}),
                ),
            ),
            (
                "clusters",
                x(
                    "variable_width_histogram",
                    json!({"field": "labels.os", "buckets": 2}),
                ),
            ),
            ("a sum", x("sum", json!({"field": "path"}))),
            (
                "a weight",
                x(
                    "weighted_avg",
                    json!({"value": {"field": "labels.os"}, "weight": {"field": "path"}}),
                ),
            ),
            (
                "a format",
                x("terms", json!({"field": "labels.os", "format": "0.0"})),
            ),
            (
                "distances",
                x(
                    "geo_distance",
                    json!({"field": "area", "origin": "1,2", "ranges": [{"to": 1}]}),
                ),
            ),
            (
                "words",
                x("significant_text", json!({"field": "labels.os"})),
            ),
            (
                "words of all",
                x("significant_text", json!({"field": "labels"})),
            ),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}
