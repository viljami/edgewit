use std::cmp::Ordering;

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn field(kind: SortKind, descending: bool, missing_first: bool) -> SortField {
    SortField {
        spec: SortSpec {
            field: "f".into(),
            descending,
            missing_first,
        },
        kind,
    }
}

#[rstest]
#[case::long_ascending(SortKind::Long, false, Key::Long(i64::MAX))]
#[case::long_descending(SortKind::Long, true, Key::Long(i64::MIN))]
#[case::int_ascending(SortKind::Int, false, Key::Long(i32::MAX.into()))]
#[case::double_descending(SortKind::Double, true, Key::Double(f64::NEG_INFINITY))]
#[case::keyword(SortKind::Keyword, false, Key::Text(None))]
fn missing_values_sort_last(
    #[case] kind: SortKind,
    #[case] descending: bool,
    #[case] expected: Key,
) {
    assert_eq!(field(kind, descending, false).missing(), expected);
}

#[test]
fn missing_keywords_go_last_in_both_directions() {
    for descending in [false, true] {
        let sort = field(SortKind::Keyword, descending, false);
        let present = Key::Text(Some("a".into()));
        assert_eq!(sort.compare(&present, &Key::Text(None)), Ordering::Less);
    }
}

#[rstest]
#[case::infinity(SortKind::Double, Key::Double(f64::INFINITY), json!("Infinity"))]
#[case::float_precision(SortKind::Float, Key::Double(f64::from(1.1_f32)), json!(1.1))]
#[case::missing_keyword(SortKind::Keyword, Key::Text(None), Value::Null)]
#[case::long(SortKind::Long, Key::Long(-3), json!(-3))]
fn keys_render_as_opensearch_shows_them(
    #[case] kind: SortKind,
    #[case] key: Key,
    #[case] expected: Value,
) {
    assert_eq!(field(kind, false, false).render(&key), expected);
}

#[test]
fn scores_render_with_their_shortest_text() {
    assert_eq!(score_value(1.315_066_8), json!(1.315_066_8));
}

#[test]
fn score_text_breaks_ties_toward_an_even_digit_as_java() {
    // 0.337890625 exactly: 0.33789062 and 0.33789063 are equally close; Java writes the first.
    let tie = f32::from_bits(1_051_525_120);
    assert_eq!(score_value(tie).to_string(), "0.33789062");
    assert_eq!(java_text(tie), "0.33789062");
    assert_eq!(java_text(1.315_066_8), "1.3150668");
    assert_eq!(java_text(1.0), "1");
}
