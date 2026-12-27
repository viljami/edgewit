//! What is read as a shape, and how it is shown. `tests/documents.tsv` and `tests/queries.tsv` have the answers of
//! OpenSearch 3.10.1 to each shape in a document and in a query; an empty one means that it takes the shape.

use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Reading, Surface, area::Area, pieces::Indexable, query::parts, read, read_query, shown,
};
use crate::error::IndexError;

const PLAIN: Reading = Reading {
    right: true,
    coerce: false,
    ignore_z: true,
    on: Surface::Globe,
};

/// The type and the reason of the error and of those that caused it.
fn causes(error: &IndexError) -> String {
    let own = format!("{}: {}", error.kind.as_str(), error.reason);
    let cause = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref());
    match cause {
        Some(cause) => format!("{own} <- {}", causes(cause)),
        None => own,
    }
}

#[test]
fn shapes_of_documents_are_read_as_opensearch_reads_them() {
    for line in include_str!("tests/documents.tsv").lines() {
        let [how, value, expected]: [&str; 3] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let how = match how {
            "coerce" => Reading {
                coerce: true,
                ..PLAIN
            },
            "ignore_z_value" => Reading {
                ignore_z: false,
                ..PLAIN
            },
            _ => PLAIN,
        };
        let value: Value = serde_json::from_str(value).unwrap();
        let answer = read(&value, how).and_then(|shape| Indexable::of(&shape, how.right));
        let answer = answer.err().map(|error| causes(&error)).unwrap_or_default();
        let built = "x_content_parse_exception: Failed to build [geojson] after last required field arrived <- ";
        assert_eq!(answer, expected.replace("(built) ", built), "{value}");
    }
}

#[test]
fn shapes_of_queries_are_read_as_opensearch_reads_them() {
    for line in include_str!("tests/queries.tsv").lines() {
        let (value, expected) = line.split_once('\t').unwrap();
        let value: Value = serde_json::from_str(value).unwrap();
        let answer = match read_query(&value) {
            Err(error) => causes(&error),
            Ok(None) => {
                "illegal_argument_exception: either shape or indexedShapeId is required".to_owned()
            }
            Ok(Some(shape)) => parts(&shape).err().map_or_else(String::new, |error| {
                format!(
                    "query_shard_exception: failed to create query: {}",
                    error.reason
                )
            }),
        };
        assert_eq!(answer, expected, "{value}");
    }
}

#[rstest]
#[case::point(json!({"type": "Point", "coordinates": [1.0, 2.5]}), "POINT (1.0 2.5)")]
#[case::high(json!({"type": "Point", "coordinates": [1.0, 2.0, 3.0]}), "POINT (1.0 2.0 3.0)")]
#[case::line(json!({"type": "LineString", "coordinates": [[1.0, 2.0], [3.0, 4.0]]}), "LINESTRING (1.0 2.0, 3.0 4.0)")]
#[case::points(json!({"type": "MultiPoint", "coordinates": [[1.0, 2.0], [3.0, 4.0]]}), "MULTIPOINT (1.0 2.0, 3.0 4.0)")]
#[case::lines(
    json!({"type": "MultiLineString", "coordinates": [[[1.0, 2.0], [3.0, 4.0]], [[5.0, 6.0], [7.0, 8.0]]]}),
    "MULTILINESTRING ((1.0 2.0, 3.0 4.0),(5.0 6.0, 7.0 8.0))"
)]
#[case::area(
    json!({"type": "Polygon", "coordinates": [
        [[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 0.0]], [[5.0, 1.0], [6.0, 2.0], [6.0, 1.0], [5.0, 1.0]]]}),
    "POLYGON ((0.0 0.0, 9.0 0.0, 9.0 9.0, 0.0 0.0), (5.0 1.0, 6.0 2.0, 6.0 1.0, 5.0 1.0))"
)]
#[case::areas(
    json!({"type": "MultiPolygon", "coordinates": [
        [[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 0.0]]], [[[20.0, 0.0], [29.0, 0.0], [29.0, 9.0], [20.0, 0.0]]]]}),
    "MULTIPOLYGON (((0.0 0.0, 9.0 0.0, 9.0 9.0, 0.0 0.0)),((20.0 0.0, 29.0 0.0, 29.0 9.0, 20.0 0.0)))"
)]
#[case::rectangle(json!({"type": "Envelope", "coordinates": [[1.0, 4.0], [3.0, 2.0]]}), "BBOX (1.0, 3.0, 4.0, 2.0)")]
#[case::several(
    json!({"type": "GeometryCollection", "geometries": [
        {"type": "Point", "coordinates": [1.0, 2.0]}, {"type": "LineString", "coordinates": [[1.0, 2.0], [3.0, 4.0]]}]}),
    "GEOMETRYCOLLECTION (POINT (1.0 2.0),LINESTRING (1.0 2.0, 3.0 4.0))"
)]
fn a_shape_is_shown_in_the_other_form(#[case] geojson: Value, #[case] wkt: &str) {
    let text = Value::from(wkt);
    assert_eq!(shown(&geojson, Some("wkt"), PLAIN).unwrap(), text);
    assert_eq!(shown(&text, Some("geojson"), PLAIN).unwrap(), geojson);
    assert_eq!(shown(&text, None, PLAIN).unwrap(), geojson);
}

#[test]
fn a_shape_in_the_form_asked_for_stays_as_it_was_given() {
    let (text, object) = (
        json!("point(1 2)"),
        json!({"coordinates": [1, 2], "type": "POINT"}),
    );
    assert_eq!(shown(&text, Some("wkt"), PLAIN).unwrap(), text);
    assert_eq!(shown(&object, None, PLAIN).unwrap(), object);
    let error = shown(&object, Some("x"), PLAIN).unwrap_err();
    assert_eq!(error.reason, "Unrecognized geometry format [x].");
}

#[test]
fn a_circle_is_shown_with_its_radius_in_metres() {
    let circle = json!({"type": "circle", "coordinates": [1, 2], "radius": "2km"});
    let text = json!("CIRCLE (1.0 2.0 2000.0)");
    assert_eq!(shown(&circle, Some("wkt"), PLAIN).unwrap(), text);
    assert_eq!(
        shown(&text, Some("geojson"), PLAIN).unwrap(),
        json!({"type": "Circle", "coordinates": [1.0, 2.0], "radius": "2000.0m"})
    );
    let shape = read_query(&circle).unwrap().unwrap();
    let parts = parts(&shape).unwrap();
    assert!(matches!(&*parts, [Area::Circle { metres, .. }] if (1999.9..2000.1).contains(metres)));
}

#[rstest]
#[case::line(json!("LINESTRING (0 0, 3601 0)"), "3601.0")]
#[case::area(json!("POLYGON ((0 0, 5 0, -3600.5 5, 0 0))"), "-3600.5")]
fn a_shape_that_goes_around_too_often_is_refused(#[case] shape: Value, #[case] far: &str) {
    let expected = format!("invalid longitude {far}; must be between -3600.0 and 3600.0");
    let read = read(&shape, PLAIN).unwrap();
    assert_eq!(Indexable::of(&read, true).unwrap_err().reason, expected);
    assert_eq!(parts(&read).unwrap_err().reason, expected);
}
