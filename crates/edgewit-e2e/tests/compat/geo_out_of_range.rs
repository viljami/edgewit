//! `geo_bounding_box` and `geo_distance` with places that are out of range, and with a field that the index lacks.
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geodistance/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The points that `query` finds, which lie on no edge of the shapes below.
async fn found(query: Value) -> Vec<String> {
    let name = unique_name("geo-range");
    let body = json!({"mappings": {"properties": {"g": {"type": "geo_point"}}}});
    put_index(&name, Some(&body)).await;
    let points = [
        [2.5, 1.5],
        [178.5, 9.5],
        [-178.5, 9.5],
        [2.5, 85.5],
        [178.5, 85.5],
        [91.5, -45.5],
    ];
    let lines = points.iter().enumerate().map(|(id, point)| {
        format!(
            "{}\n{}\n",
            json!({"index": {"_id": id.to_string()}}),
            json!({"g": point})
        )
    });
    let bulk: String = lines.collect::<Vec<_>>().concat();
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    let body = json!({ "query": query }).to_string();
    let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
    delete_index_quietly(&name).await;
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let mut ids: Vec<String> = hits
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[rstest]
#[case::whole_world(json!({"top": 90, "left": -540, "bottom": -90, "right": 180}), &["0", "1", "2", "3", "4", "5"])]
#[case::one_turn(json!({"top": 90, "left": 10, "bottom": -90, "right": 370}), &["0", "1", "2", "3", "4", "5"])]
#[case::one_turn_back(json!({"top": 90, "left": 370, "bottom": -90, "right": 10}), &[])]
#[case::past_the_date_line(json!({"top": 20, "left": 170, "bottom": 0, "right": 190}), &["1", "2"])]
#[case::over_the_pole(json!({"top": 100, "left": 160, "bottom": 0, "right": 5}), &["0"])]
#[case::in_range(json!({"top": 20, "left": 0, "bottom": 0, "right": 5}), &["0"])]
#[tokio::test]
async fn a_box_is_brought_into_range(#[case] sides: Value, #[case] expected: &[&str]) {
    let query = json!({"geo_bounding_box": {"g": sides, "validation_method": "coerce"}});
    assert_eq!(found(query).await, expected);
}

#[rstest]
#[case::past_the_date_line(json!([181, 9.5]), &["1", "2"])]
#[case::over_the_pole(json!([2.5, 94.5]), &["4"])]
#[case::in_range(json!([2.5, 1.5]), &["0"])]
#[tokio::test]
async fn a_circle_is_brought_into_range(#[case] at: Value, #[case] expected: &[&str]) {
    let query = json!({"geo_distance": {
        "g": at,
        "distance": "300km",
        "validation_method": "COERCE",
        "_name": "near",
        "boost": 2,
    }});
    assert_eq!(found(query).await, expected);
}

#[tokio::test]
async fn a_missing_field_may_be_ignored() {
    let query = json!({"geo_distance": {"zz": [1, 1], "distance": "1km", "ignore_unmapped": true}});
    assert!(found(query).await.is_empty());
}
