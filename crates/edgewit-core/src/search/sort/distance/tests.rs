use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{error::ErrorKind, mapping::Mappings, search::sort::resolve::On};

fn spec(points: &[(f64, f64)]) -> (SortSpec, Away) {
    let away = Away {
        from: points
            .iter()
            .map(|&(lat, lon)| Point { lat, lon })
            .collect(),
        is_plane: true,
        unit: 1.0,
        validation: Validation::Strict,
        ignore_unmapped: false,
    };
    (SortSpec::new("g", false), away)
}

fn resolved(spec: &SortSpec, away: &Away) -> Result<SortField, IndexError> {
    let mappings = json!({"properties": {
        "g": {"type": "geo_point"},
        "a": {"type": "alias", "path": "g"},
        "n": {"type": "long"},
        "o": {"properties": {"x": {"type": "long"}}},
    }});
    let mappings = Mappings::parse(&mappings).unwrap();
    let on = On {
        allows_unmapped: true,
        mappings: &mappings,
        index: "i",
        uuid: "u",
        meta: None,
        documents: true,
        masks: None,
    };
    field(&on, spec, away)
}

#[test]
fn a_document_without_a_place_is_infinitely_far() {
    let (mut spec, away) = spec(&[(1.0, 2.0)]);
    spec.field = "a".to_owned();
    let field = resolved(&spec, &away).unwrap();
    assert_eq!(field.missing, Key::Double(f64::INFINITY));
    assert_eq!(
        (field.kind, field.spec.field.as_str()),
        (SortKind::Distance, "g")
    );
    assert!(field.is_mapped);
}

/// Only the nearest place in metres to one point is measured on the globe whatever was asked.
#[test]
fn the_nearest_place_in_metres_knows_no_plane() {
    let is_plane =
        |spec: &SortSpec, away: &Away| resolved(spec, away).unwrap().spec.away.unwrap().is_plane;
    let (nearest, away) = spec(&[(1.0, 2.0)]);
    assert!(!is_plane(&nearest, &away));
    let with = |mode| SortSpec {
        mode: Some(mode),
        ..nearest.clone()
    };
    assert!(!is_plane(&with(SortMode::Min), &away));
    assert!(is_plane(&with(SortMode::Max), &away));
    assert!(is_plane(&SortSpec::new("g", true), &away));
    assert!(is_plane(
        &nearest,
        &Away {
            unit: 1000.0,
            ..away
        }
    ));
    assert!(is_plane(&nearest, &spec(&[(1.0, 2.0), (3.0, 4.0)]).1));
}

#[rstest]
#[case::latitude((91.0, 0.0), "illegal latitude value [91.0] for [GeoDistanceSort] for field [g].")]
#[case::longitude((0.0, -181.5), "illegal longitude value [-181.5] for [GeoDistanceSort] for field [g].")]
fn a_point_off_the_globe_is_refused(#[case] point: (f64, f64), #[case] reason: &str) {
    let (spec, away) = spec(&[(0.0, 0.0), point]);
    let err = resolved(&spec, &away).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::ParseException, reason)
    );
}

#[test]
fn a_point_off_the_globe_is_moved_or_kept() {
    let (spec, away) = spec(&[(0.0, 190.0), (0.0, 0.0)]);
    let lon = |validation| {
        let away = Away {
            validation,
            ..away.clone()
        };
        resolved(&spec, &away).unwrap().spec.away.unwrap().from[0].lon
    };
    assert_eq!(lon(Validation::Coerce).to_bits(), (-170.0_f64).to_bits());
    assert_eq!(
        lon(Validation::IgnoreMalformed).to_bits(),
        190.0_f64.to_bits()
    );
}

#[test]
fn the_nearest_place_to_a_point_off_the_globe_is_refused() {
    let (spec, mut away) = spec(&[(-91.0, 0.0)]);
    away.validation = Validation::IgnoreMalformed;
    let err = resolved(&spec, &away).unwrap_err();
    assert_eq!(
        err.reason,
        "invalid latitude -91.0; must be between -90.0 and 90.0"
    );
}

#[rstest]
#[case::unmapped("x", "failed to find mapper for [x] for geo distance based sort")]
#[case::object("o", "failed to find mapper for [o] for geo distance based sort")]
#[case::number(
    "n",
    "[_geo_distance] needs a field of type [geo_point], but [n] is of type [long]"
)]
fn a_field_without_places_is_refused(#[case] name: &str, #[case] reason: &str) {
    let (mut spec, mut away) = spec(&[(0.0, 0.0)]);
    spec.field = name.to_owned();
    assert_eq!(resolved(&spec, &away).unwrap_err().reason, reason);
    away.ignore_unmapped = true;
    let found = resolved(&spec, &away).map(|field| field.is_mapped);
    assert_eq!(found.ok(), (name != "n").then_some(false));
}
