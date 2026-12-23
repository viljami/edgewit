use rstest::rstest;

use tantivy::{
    Index, IndexWriter, TantivyDocument,
    schema::{JsonObjectOptions, Schema},
};

use super::{slotting::width, *};
use crate::{
    aggs::{
        calendar::{self, DAY, HOUR},
        keyed::MAX_SLOTS,
        request::{Calendar, Interval},
        values::{Typed, to_f64, to_i64},
    },
    store::FIELDS,
};

/// Values on both sides of bucket edges, before and after 1970.
const TIMES: [i64; 9] = [
    -7 * DAY - 1,
    -DAY,
    -1,
    0,
    1,
    HOUR - 1,
    HOUR,
    3 * DAY + 5,
    1_000_000_000_000,
];

#[rstest]
#[case::minute(Interval::Calendar(Calendar::Minute))]
#[case::hour(Interval::Calendar(Calendar::Hour))]
#[case::day(Interval::Calendar(Calendar::Day))]
#[case::week(Interval::Calendar(Calendar::Week))]
#[case::fixed(Interval::Fixed(90_000))]
fn equal_width_slots_match_calendar_keys(#[case] interval: Interval) {
    let (phase, width) = width(interval).unwrap();
    let rule = Rule::Width { phase, width };
    for a in TIMES {
        for b in TIMES {
            assert_eq!(
                rule.index(a) == rule.index(b),
                calendar::round(interval, a) == calendar::round(interval, b),
                "{a} and {b}"
            );
        }
    }
}

#[test]
fn months_have_no_equal_width_slots() {
    assert!(width(Interval::Calendar(Calendar::Month)).is_none());
    assert!(width(Interval::Calendar(Calendar::Year)).is_none());
}

#[test]
fn histogram_slots_match_histogram_keys() {
    let (interval, offset) = (2.5, 1.0);
    let rule = Rule::Histogram { interval, offset };
    let key = |x: i64| to_i64(((to_f64(x) - offset) / interval).floor());
    for x in -10..10 {
        assert_eq!(rule.index(x), key(x), "{x}");
    }
}

#[rstest]
#[case::identity(Rule::Identity)]
#[case::hours(Rule::Width { phase: 0, width: HOUR })]
#[case::weeks(Rule::Width { phase: -3 * DAY, width: 7 * DAY })]
fn a_span_holds_exactly_the_values_of_its_index(#[case] rule: Rule) {
    for x in TIMES {
        let (low, high) = rule.span(rule.index(x)).unwrap();
        assert!(low <= x && x <= high, "{x}");
        assert_eq!(rule.index(low), rule.index(x));
        assert_eq!(rule.index(high), rule.index(x));
        assert_ne!(rule.index(low - 1), rule.index(x));
        assert_ne!(rule.index(high + 1), rule.index(x));
    }
}

/// A segment with a document for each of `values` values of the keyword `k`.
fn segment(values: usize) -> SegmentReader {
    let mut schema = Schema::builder();
    let field = schema.add_json_field(FIELDS, JsonObjectOptions::default().set_fast("raw"));
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for n in 0..values {
        let mut doc = TantivyDocument::new();
        let value = serde_json::json!({"k": format!("{n:06}")});
        doc.add_object(field, serde_json::from_value(value).unwrap());
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    index.reader().unwrap().searcher().segment_reader(0).clone()
}

#[test]
fn a_keyword_has_a_slot_per_value_however_many_there_are() {
    let values = MAX_SLOTS + 10;
    let segment = segment(values);
    let columns = Columns::open(&segment, "k").unwrap();
    let aggs = r#"{"aggs": {"k": {"terms": {"field": "k"}}}}"#;
    let body = crate::json_tree::parse(aggs).unwrap();
    let request = crate::search::request::search(Some(&body), None, None).unwrap();
    let agg = &request.aggs.unwrap()[0];

    let slots = slotting(agg, &Typed::Keyword, &columns);

    assert!(
        matches!(slots, Slotting::Ordinals { count } if count == values),
        "{slots:?}"
    );
}
