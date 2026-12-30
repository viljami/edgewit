use std::cmp::Ordering;

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn field(kind: SortKind, descending: bool) -> SortField {
    SortField {
        spec: SortSpec::new("f", descending),
        kind,
        missing: Key::Text(None),
        dates: None,
        is_mapped: true,
        picked: None,
        script: None,
        masks: None,
    }
}

#[test]
fn missing_keywords_go_last_in_both_directions() {
    for descending in [false, true] {
        let sort = field(SortKind::Keyword, descending);
        let present = Key::Text(Some("a".into()));
        assert_eq!(sort.compare(&present, &Key::Text(None)), Ordering::Less);
    }
}

#[rstest]
#[case::infinity(SortKind::Double, Key::Double(f64::INFINITY), json!("Infinity"))]
#[case::not_a_number(SortKind::Float, Key::Double(f64::NAN), json!("NaN"))]
#[case::float_precision(SortKind::Float, Key::Double(f64::from(1.1_f32)), json!(1.1))]
#[case::missing_keyword(SortKind::Keyword, Key::Text(None), Value::Null)]
#[case::long(SortKind::Long, Key::Long(-3), json!(-3))]
fn keys_render_as_opensearch_shows_them(
    #[case] kind: SortKind,
    #[case] key: Key,
    #[case] expected: Value,
) {
    assert_eq!(field(kind, false).render(&key), expected);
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

#[test]
fn missing_first_puts_keywords_without_a_value_first_in_both_directions() {
    for descending in [false, true] {
        let mut sort = field(SortKind::Keyword, descending);
        sort.spec.missing = Missing::First;
        let present = Key::Text(Some("a".into()));
        assert_eq!(sort.compare(&Key::Text(None), &present), Ordering::Less);
        assert_eq!(sort.compare(&present, &Key::Text(None)), Ordering::Greater);
    }
}

#[rstest]
#[case::between(Key::Long(2), Key::Double(2.5), Ordering::Less)]
#[case::above(Key::Long(3), Key::Double(2.5), Ordering::Greater)]
#[case::the_other_way(Key::Double(2.5), Key::Long(3), Ordering::Less)]
#[case::below(Key::Double(2.5), Key::Long(2), Ordering::Greater)]
#[case::equal(Key::Double(2.0), Key::Long(2), Ordering::Equal)]
#[case::nothing_before_numbers(Key::Text(None), Key::Long(i64::MIN), Ordering::Less)]
#[case::numbers_before_text(Key::Double(9.0), Key::Text(Some("1".into())), Ordering::Less)]
fn values_of_different_kinds_in_two_indices_sort_together(
    #[case] a: Key,
    #[case] b: Key,
    #[case] expected: Ordering,
) {
    assert_eq!(field(SortKind::Long, false).compare(&a, &b), expected);
    assert_eq!(
        field(SortKind::Long, true).compare(&a, &b),
        expected.reverse()
    );
}

#[test]
fn search_after_reads_the_nan_a_page_ended_on() {
    let after = field(SortKind::Double, false).after(&json!("NaN")).unwrap();
    assert!(matches!(after, Key::Double(n) if n.is_nan()));
}

#[rstest]
#[case::none(None, false, true)]
#[case::min_ascending(Some(SortMode::Min), false, true)]
#[case::max_ascending(Some(SortMode::Max), false, false)]
#[case::min_descending(Some(SortMode::Min), true, false)]
#[case::max_descending(Some(SortMode::Max), true, true)]
#[case::avg(Some(SortMode::Avg), false, false)]
fn the_default_mode_sorts_by_the_best_value(
    #[case] mode: Option<SortMode>,
    #[case] descending: bool,
    #[case] expected: bool,
) {
    let mut sort = field(SortKind::Long, descending);
    sort.spec.mode = mode;
    assert_eq!(sort.by_best(), expected);
}

#[rstest]
#[case::float(SortKind::Float, f64::from(0.1_f32))]
#[case::double(SortKind::Double, 0.1)]
fn search_after_reads_a_number_at_the_precision_of_the_field(
    #[case] kind: SortKind,
    #[case] expected: f64,
) {
    let after = field(kind, false).after(&json!(0.1)).unwrap();
    assert_eq!(after, Key::Double(expected));
}

#[rstest]
#[case::above(f64::INFINITY)]
#[case::below(f64::NEG_INFINITY)]
fn search_after_reads_back_an_infinite_number(#[case] number: f64) {
    let sort = field(SortKind::Double, false);
    let shown = sort.render(&Key::Double(number));
    assert_eq!(sort.after(&shown).unwrap(), Key::Double(number));
}
