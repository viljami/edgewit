use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{error::ErrorKind, mapping::Mappings};

fn among(path: &str) -> Among {
    Among {
        path: Some(path.to_owned()),
        ..Among::default()
    }
}

fn inside(outer: Among, inner: Among) -> Among {
    Among {
        nested: Some(Box::new(inner)),
        ..outer
    }
}

fn checked(spec: &SortSpec) -> Result<SortField, IndexError> {
    let mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"},
        "box": {"properties": {"x": {"type": "long"}}},
        "o": {"type": "nested", "properties": {
            "n": {"type": "long"},
            "g": {"type": "geo_point"},
            "p": {"type": "nested", "properties": {"n": {"type": "long"}}},
        }},
    }}))
    .unwrap();
    let on = On {
        allows_unmapped: true,
        mappings: &mappings,
        index: "i",
        uuid: "u",
        meta: None,
        documents: true,
        masks: None,
    };
    on.field(spec)
}

fn by(field: &str, among: Among) -> SortSpec {
    SortSpec {
        among: Some(among),
        ..SortSpec::new(field, false)
    }
}

#[rstest]
#[case::unmapped(
    among("gone"),
    "[nested] failed to find nested object under path [gone]"
)]
#[case::a_field(among("n"), "[nested] failed to find nested object under path [n]")]
#[case::an_object(
    among("box"),
    "[nested] nested object under path [box] is not of nested type"
)]
#[case::the_inner_one(
    inside(among("o"), among("box")),
    "[nested] nested object under path [box] is not of nested type"
)]
#[case::a_count_inside(
    inside(among("o"), Among { max_children: Some(1), ..among("o.p") }),
    "max_children is only supported on top level of nested sort"
)]
fn a_path_without_objects_is_refused(#[case] among: Among, #[case] reason: &str) {
    let err = checked(&by("o.n", among)).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str(), err.index.as_deref()),
        (ErrorKind::QueryShardException, reason, Some("i"))
    );
}

#[test]
fn the_middle_of_objects_is_refused() {
    let median = |among| SortSpec {
        mode: Some(SortMode::Median),
        ..by("o.n", among)
    };
    let err = checked(&median(among("o"))).unwrap_err();
    assert_eq!(err.reason, "Unsupported sort mode: MEDIAN");
    // Without a path it is no sort by objects.
    checked(&median(Among::default())).unwrap();
}

#[rstest]
#[case::one_level(inside(among("o"), among("o.p")))]
#[case::with_a_count(Among { max_children: Some(1), ..among("o") })]
#[case::no_path(Among { max_children: Some(1), ..Among::default() })]
#[case::no_path_inside(inside(among("o"), inside(Among::default(), among("gone"))))]
fn a_sort_by_objects(#[case] among: Among) {
    checked(&by("o.n", among)).unwrap();
}

#[test]
fn nothing_is_asked_of_an_unmapped_field() {
    let spec = SortSpec {
        unmapped_type: Some("long".to_owned()),
        ..by("gone.n", among("gone"))
    };
    let field = checked(&spec).unwrap();
    assert!(!field.is_mapped && field.picked.is_none());
}

#[rstest]
#[case::none(0b1101, 0, 0)]
#[case::one(0b1100, 1, 0b0100)]
#[case::two(0b1101, 2, 0b0101)]
#[case::more_than_there_are(0b1101, 9, 0b1101)]
#[case::every_bit(u64::MAX, 63, u64::MAX >> 1)]
fn the_first_objects(#[case] found: u64, #[case] most: usize, #[case] expected: u64) {
    assert_eq!(first(found, most), expected);
}
