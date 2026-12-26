use std::{cmp::Ordering, ops::Bound};

use rstest::rstest;
use serde_json::Value;
use tantivy::{
    Index, IndexWriter, TantivyDocument,
    schema::{JsonObjectOptions, Schema},
};

use super::*;

/// One segment with a document for each of `values`, an object of fields.
pub(in crate::search) fn segment(values: impl Iterator<Item = Value>) -> SegmentReader {
    let mut schema = Schema::builder();
    let field = schema.add_json_field(FIELDS, JsonObjectOptions::default().set_fast("raw"));
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for value in values {
        let mut doc = TantivyDocument::new();
        doc.add_object(field, serde_json::from_value(value).unwrap());
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    let searcher = index.reader().unwrap().searcher();
    searcher.segment_reader(0).clone()
}

#[rstest]
#[case::integers(Num::Int(2), Num::Int(10), Ordering::Less)]
#[case::mixed(Num::Int(3), Num::Float(2.5), Ordering::Greater)]
#[case::past_a_long(Num::Int(i64::MAX), Num::of(1 << 63), Ordering::Less)]
#[case::before_past_a_long(Num::of(1 << 63), Num::Int(-1), Ordering::Greater)]
#[case::both_past_a_long(Num::Big(u64::MAX - 1), Num::Big(u64::MAX), Ordering::Less)]
#[case::past_a_long_and_a_fraction(Num::Big(u64::MAX), Num::Float(1.5), Ordering::Greater)]
#[case::equal_mixed(Num::Int(2), Num::Float(2.0), Ordering::Equal)]
fn numbers_compare_across_kinds(#[case] a: Num, #[case] b: Num, #[case] expected: Ordering) {
    assert_eq!(a.compare(b), expected);
}

#[rstest]
#[case::inside(Num::Int(5), true)]
#[case::on_inclusive_lower(Num::Int(1), true)]
#[case::on_exclusive_upper(Num::Int(9), false)]
#[case::below(Num::Float(0.5), false)]
fn within_respects_bound_kinds(#[case] n: Num, #[case] expected: bool) {
    let lower = Bound::Included(Num::Int(1));
    let upper = Bound::Excluded(Num::Int(9));
    assert_eq!(within(n, &lower, &upper), expected);
}

#[rstest]
#[case::inclusive(Bound::Included(Num::Int(2)), Bound::Included(Num::Int(5)), Some((2, 5)))]
#[case::exclusive(Bound::Excluded(Num::Int(2)), Bound::Excluded(Num::Int(5)), Some((3, 4)))]
#[case::open(Bound::Unbounded, Bound::Unbounded, Some((i128::MIN, i128::MAX)))]
#[case::past_a_long(
    Bound::Excluded(Num::Int(i64::MAX)),
    Bound::Included(Num::Big(u64::MAX)),
    Some((1 << 63, u64::MAX.into()))
)]
#[case::float_bound(Bound::Included(Num::Float(1.5)), Bound::Unbounded, None)]
fn whole_ranges_hold_the_numbers_within_the_bounds(
    #[case] lower: Bound<Num>,
    #[case] upper: Bound<Num>,
    #[case] expected: Option<(i128, i128)>,
) {
    assert_eq!(whole_range(&lower, &upper), expected);
}

#[rstest]
#[case::inside((2, 3), Some(2..=3))]
#[case::around((i128::MIN, i128::MAX), Some(1..=9))]
#[case::over_the_start((-5, 4), Some(1..=4))]
#[case::over_the_end((4, 100), Some(4..=9))]
#[case::one_number((9, 9), Some(9..=9))]
#[case::below((-5, 0), None)]
#[case::above((10, 12), None)]
#[case::upside_down((5, 4), None)]
fn ranges_are_clipped_to_the_column(
    #[case] range: (i128, i128),
    #[case] expected: Option<RangeInclusive<i64>>,
) {
    assert_eq!(clip(range, 1, 9), expected);
}

#[test]
fn float_ranges_step_past_excluded_bounds() {
    let range = float_range(
        &Bound::Excluded(Num::Int(1)),
        &Bound::Excluded(Num::Float(2.0)),
    )
    .unwrap();
    assert_eq!(range.start().to_bits(), 1.0_f64.next_up().to_bits());
    assert_eq!(range.end().to_bits(), 2.0_f64.next_down().to_bits());
    assert!(
        float_range(
            &Bound::Excluded(Num::Float(1.0)),
            &Bound::Included(Num::Float(1.0))
        )
        .is_none()
    );
}
