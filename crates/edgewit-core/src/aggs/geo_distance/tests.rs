use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

fn rings(body: &Value) -> Rings {
    match kind_of("geo_distance", body) {
        Ok(AggKind::GeoDistance(rings)) => *rings,
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::text(json!("1.5,2.5"))]
#[case::list(json!([2.5, 1.5]))]
#[case::object(json!({"lat": 1.5, "lon": 2.5}))]
fn an_origin_reads_in_every_form(
    #[case] origin: Value,
    #[values("origin", "center", "point", "por")] name: &str,
) {
    let found = rings(&json!({"field": "at", name: origin, "unit": "km"}));

    let expected = Distance {
        origin: Point { lat: 1.5, lon: 2.5 },
        is_plane: false,
        unit: 1000.0,
    };
    assert_eq!(found.distance, expected);
}

#[rstest]
#[case::plane("PLANE", true)]
#[case::arc("arc", false)]
fn a_distance_is_measured_on_a_plane_or_an_arc(#[case] name: &str, #[case] is_plane: bool) {
    let found = rings(&json!({"field": "at", "origin": "1,2", "distance_type": name}));

    assert_eq!(found.distance.is_plane, is_plane);
}

#[test]
fn rings_show_in_the_order_asked() {
    let found = rings(&json!({"field": "at", "origin": "1,2", "ranges": [
        {"from": 5}, {"to": 5.5}, {"key": "named", "from": "1", "to": "2"}, {"from": null},
    ]}));

    let shown: Vec<Value> = found
        .shown()
        .map(|(key, bounds)| json!([key, bounds]))
        .collect();
    let expected = [
        json!(["5.0-*", {"from": 5.0}]),
        json!(["*-5.5", {"from": 0.0, "to": 5.5}]),
        json!(["named", {"from": 1.0, "to": 2.0}]),
        json!(["*-*", {"from": 0.0}]),
    ];
    assert_eq!(shown, expected);
}

#[rstest]
#[case::unit(json!({"unit": "parsec"}), "No distance unit match [parsec]")]
#[case::way(json!({"distance_type": "Curve"}), "No geo distance for [curve]")]
#[case::three_dimensions(json!({"origin": [1, 2, 3]}), "malformed [origin]: a geo point array must be of the form [lon, lat]")]
#[case::half_a_place(
    json!({"origin": {"lat": 1}}),
    "malformed [lat] geo point object. either [lat] or [lon] (or both) are missing"
)]
#[case::one_text_bound(json!({"ranges": [{"from": "1"}]}), "Cannot invoke \"String.length()\" because \"in\" is null")]
#[case::bound(json!({"ranges": [{"from": "x", "to": "1"}]}), "For input string: \"x\"")]
#[case::list(json!({"ranges": [{"from": [1]}]}), "Failed to parse object: unexpected token [START_ARRAY] found")]
#[case::flag(json!({"ranges": [{"foo": true}]}), "Failed to parse object: unexpected token [VALUE_BOOLEAN] found")]
#[case::other(json!({"ranges": [{"foo": 1}]}), "Failed to parse object: unknown field [foo] found")]
#[case::number(json!({"ranges": [5]}), "Failed to parse object: unexpected token [END_ARRAY] found")]
fn a_bad_parameter_is_refused(#[case] body: Value, #[case] why: &str) {
    let mut all = json!({"field": "at"});
    all.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());

    assert_eq!(cause(kind_of("geo_distance", &all)), why);
}

#[test]
fn an_origin_is_needed() {
    let refused = kind_of("geo_distance", &json!({"field": "at"})).unwrap_err();

    assert_eq!(refused.reason, "Aggregation [x] must define an [origin].");
}
