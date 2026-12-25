//! `geo_bounding_box` and `geo_distance` with places that are out of range. OpenSearch 3.10.1 finds the same points: the
//! compat test `geo_out_of_range` asks it.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// Points that are on no edge of the boxes below.
#[fixture]
#[once]
fn points() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"g": {"type": "geo_point"}}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let points = [
        [2.5, 1.5],
        [178.5, 9.5],
        [-178.5, 9.5],
        [2.5, 85.5],
        [178.5, 85.5],
        [91.5, -45.5],
    ];
    for (id, point) in points.iter().enumerate() {
        items.put(&id.to_string(), &json!({"g": point}));
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::whole_world(json!({"top": 90, "left": -540, "bottom": -90, "right": 180}), &["0", "1", "2", "3", "4", "5"])]
#[case::one_turn(json!({"top": 90, "left": 10, "bottom": -90, "right": 370}), &["0", "1", "2", "3", "4", "5"])]
#[case::one_turn_back(json!({"top": 90, "left": 370, "bottom": -90, "right": 10}), &[])]
#[case::past_the_date_line(json!({"top": 20, "left": 170, "bottom": 0, "right": 190}), &["1", "2"])]
#[case::over_the_pole(json!({"top": 100, "left": 160, "bottom": 0, "right": 5}), &["0"])]
#[case::in_range(json!({"top": 20, "left": 0, "bottom": 0, "right": 5}), &["0"])]
fn a_box_is_brought_into_range(points: &Items, #[case] sides: Value, #[case] expected: &[&str]) {
    let query = json!({"geo_bounding_box": {"g": sides, "validation_method": "coerce"}});
    assert_eq!(found(points, &query), expected);
}

#[rstest]
#[case::past_the_date_line(json!([181, 9.5]), &["1", "2"])]
#[case::over_the_pole(json!([2.5, 94.5]), &["4"])]
#[case::in_range(json!([2.5, 1.5]), &["0"])]
fn a_circle_is_brought_into_range(points: &Items, #[case] at: Value, #[case] expected: &[&str]) {
    let query = json!({"geo_distance": {
        "g": at,
        "distance": "300km",
        "validation_method": "COERCE",
        "_name": "near",
        "boost": 2,
    }});
    assert_eq!(found(points, &query), expected);
}

#[rstest]
fn a_missing_field_may_be_ignored(points: &Items) {
    let query = json!({"geo_distance": {"zz": [1, 1], "distance": "1km", "ignore_unmapped": true}});
    assert!(found(points, &query).is_empty());
}

fn found(items: &Items, query: &Value) -> Vec<String> {
    let mut ids = items.ids(&json!({ "query": query }));
    ids.sort();
    ids
}
