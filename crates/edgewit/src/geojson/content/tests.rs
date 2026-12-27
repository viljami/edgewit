use rstest::rstest;
use serde_json::{Value, json};

use super::{Content, Limits, MOST};

const LIMITS: Limits = Limits {
    points: 1,
    holes: 1,
    shapes: 1,
    depth: 1,
};

fn read(data: &Value) -> Result<Content, String> {
    let body = json!({"index": "i", "type": "geo_shape", "data": data}).to_string();
    Content::read(body.as_bytes(), LIMITS).map_err(|error| error.reason().to_owned())
}

#[test]
fn features_are_taken_out_of_collections() {
    let feature = |id: &str| json!({"type": "Feature", "id": id});
    let content = read(&json!([
        feature("a"),
        {"type": "FEATURECOLLECTION", "features": [feature("b"), feature(" ")]},
        {"type": "FeatureCollection"},
        {"type": "Point"},
    ]))
    .unwrap();
    assert_eq!(content.field, "location");
    let ids = content.features.iter().map(|feature| feature.id.as_deref());
    assert_eq!(ids.collect::<Vec<_>>(), [Some("a"), Some("b"), None]);
    assert_eq!(
        Value::from(content.features[1].source.clone()),
        feature("b")
    );
}

#[test]
fn an_upload_has_so_many_features_at_most() {
    let features =
        |count| json!([{"type": "FeatureCollection", "features": vec![json!({}); count]}]);
    assert_eq!(read(&features(MOST)).unwrap().features.len(), MOST);
    let why = "Received 10001 features, but, cannot upload more than 10000 features";
    assert_eq!(read(&features(MOST + 1)).unwrap_err(), why);
}

#[rstest]
#[case::nothing(json!([null]), "input is null")]
#[case::no_type(json!([{"type": null}]), "type cannot be null")]
#[case::too_large(
    json!([{"type": "Feature", "geometry": {"type": "LineString", "coordinates": [[1, 2], [3, 4]]}}]),
    "LineString has 2 coordinates, exceeds limit of 1"
)]
fn data_that_is_no_map_is_refused(#[case] data: Value, #[case] reason: &str) {
    assert_eq!(read(&data).unwrap_err(), reason);
}
