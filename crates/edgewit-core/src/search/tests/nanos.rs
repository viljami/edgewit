//! `date_nanos`: found and sorted to the nanosecond, and read in milliseconds by all else (ADR 0180).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{
    error::ErrorKind,
    mapping::Mappings,
    moment::{PER_MILLI, Unit},
    search::column::Columns,
};

/// The nanosecond of document `b`, `2020-02-03T10:20:30.123456788Z`.
const NANOS: i64 = 1_580_725_230_123_456_788;

/// Four dates, in `n` to the nanosecond and in `d` to the millisecond, and `e` with neither.
#[fixture]
fn dates() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "date_nanos"}, "d": {"type": "date"}, "t": {"type": "text"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let values = [
        ("a", "1970-01-01"),
        ("b", "2020-02-03T10:20:30.123456788Z"),
        ("c", "2020-02-03T10:20:30.123456789Z"),
        ("d", "2020-02-04"),
    ];
    for (id, value) in values {
        items.put(id, &json!({"n": value, "d": value}));
    }
    items.put("e", &json!({"t": "x"}));
    items.engine.refresh("items").unwrap();
    items
}

fn reason(items: &Items, body: &Value) -> String {
    let error = items.search(body).unwrap_err();
    error.detail.unwrap().cause.unwrap().reason
}

#[rstest]
#[case::term(json!({"term": {"n": "2020-02-03T10:20:30.123456788Z"}}), "b")]
#[case::terms(json!({"terms": {"n": ["1970-01-01", "2020-02-03T10:20:30.123456789Z"]}}), "ac")]
#[case::above(json!({"range": {"n": {"gt": "2020-02-03T10:20:30.123456788Z"}}}), "cd")]
#[case::a_day(json!({"range": {"n": {"gte": "2020-02-03", "lte": "2020-02-03"}}}), "bc")]
#[case::a_day_elsewhere(json!({"query_string": {"query": "n:2020-02-03", "time_zone": "-14:00"}}), "d")]
fn queries_compare_nanoseconds(dates: Items, #[case] query: Value, #[case] expected: &str) {
    let mut ids = dates.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids.concat(), expected);
}

#[rstest]
#[case::nanoseconds(json!({"n": "desc"}), "dcbae", json!(1_580_774_400_000_000_000_i64))]
#[case::as_milliseconds(json!({"n": {"order": "desc", "numeric_type": "date"}}), "dbcae", json!(1_580_774_400_000_i64))]
#[case::as_nanoseconds(json!({"d": {"order": "desc", "numeric_type": "date_nanos"}}), "dbcae", json!(1_580_774_400_000_000_000_i64))]
fn sorts_count_in_their_unit(
    dates: Items,
    #[case] sort: Value,
    #[case] expected: &str,
    #[case] first: Value,
) {
    let body = json!({"sort": [sort]});
    assert_eq!(dates.ids(&body).concat(), expected);
    assert_eq!(dates.search(&body).unwrap().hits[0]["sort"], json!([first]));
}

#[rstest]
#[case::number(json!(NANOS), "cde")]
#[case::text(json!("2020-02-03T10:20:30.123456789Z"), "de")]
fn pages_go_on_after_a_date(dates: Items, #[case] after: Value, #[case] expected: &str) {
    let body = json!({"sort": [{"n": "asc"}], "search_after": [after]});
    assert_eq!(dates.ids(&body).concat(), expected);
}

#[rstest]
fn no_page_goes_on_after_null(dates: Items) {
    let body = json!({"sort": [{"n": "asc"}], "search_after": [null]});
    let expected = "Failed to parse search_after value for field [n].";
    assert_eq!(reason(&dates, &body), expected);
}

#[rstest]
fn a_range_counts_dates_in_milliseconds(dates: Items) {
    let ranges = json!([{"from": "2020-02-03"}, {"to": "2020-02-03T10:20:30.123Z"}]);
    let body = json!({"aggs": {"r": {"date_range": {"field": "n", "ranges": ranges}}}});
    let found = dates.search(&body).unwrap().aggregations.unwrap();
    let counts = [0, 1].map(|bucket| found["r"]["buckets"][bucket]["doc_count"].clone());
    assert_eq!(counts, [json!(1), json!(3)]);
}

#[rstest]
#[case::collapse(json!({"collapse": {"field": "n"}}), "unknown type for collapse field `n`, only keywords and numbers are accepted")]
#[case::collapse_on_text(json!({"collapse": {"field": "t"}}), "unknown type for collapse field `t`, only keywords and numbers are accepted")]
#[case::a_date_nanoseconds_do_not_reach(
    json!({"query": {"term": {"n": "1969-12-31"}}}),
    "failed to create query: date[1969-12-31T00:00:00Z] is before the epoch in 1970 and cannot be stored in nanosecond resolution"
)]
fn what_nanoseconds_cannot_do_is_refused(
    dates: Items,
    #[case] body: Value,
    #[case] expected: &str,
) {
    assert_eq!(reason(&dates, &body), expected);
}

#[rstest]
fn a_text_that_is_no_date_is_the_parsers_error(dates: Items) {
    let error = dates
        .search(&json!({"query": {"term": {"n": "x"}}}))
        .unwrap_err();
    let shard = error.detail.unwrap().cause.unwrap();
    let parser = shard.detail.unwrap().cause.unwrap();
    assert_eq!(parser.kind, ErrorKind::ParseException);
}

#[rstest]
#[case::decay(json!({"gauss": {"n": {"origin": "2020-02-04", "scale": "1d"}}}), "d")]
#[case::field_value(json!({"field_value_factor": {"field": "n", "missing": 0}}), "d")]
fn functions_read_the_date(dates: Items, #[case] function: Value, #[case] first: &str) {
    let body = json!({"query": {"function_score": {
        "query": {"exists": {"field": "n"}}, "functions": [function], "boost_mode": "replace",
    }}});
    assert_eq!(dates.ids(&body)[0], first);
}

#[rstest]
fn a_function_does_not_read_text(dates: Items) {
    let body = json!({"query": {"function_score": {"field_value_factor": {"field": "t"}}}});
    assert!(dates.search(&body).is_err());
}

#[rstest]
fn a_column_reads_every_value_in_the_other_unit(dates: Items) {
    let searcher = dates.targets()[0].1.searcher();
    let reader = searcher.segment_reader(0);
    let columns = Columns::in_millis(reader, "n", Some(Unit::Nanos)).unwrap();
    let column = &columns.only_i64().unwrap().values;
    let mut all = [0; 4];
    column.get_range(0, &mut all);
    let millis = NANOS / PER_MILLI;
    let last = 1_580_774_400_000;
    assert_eq!(all, [0, millis, millis, last]);
    assert_eq!(column.get_val(1), millis);
    assert_eq!(column.num_vals(), 4);
    assert_eq!((column.min_value(), column.max_value()), (0, last));
}

#[rstest]
fn a_sort_in_nanoseconds_refuses_a_date_they_do_not_reach(dates: Items) {
    let body = json!({"sort": [{"d": {"numeric_type": "date_nanos"}}]});
    dates.put("f", &json!({"d": "3000-01-01"}));
    dates.engine.refresh("items").unwrap();
    assert!(dates.search(&body).is_err());
}

#[rstest]
fn a_sort_in_nanoseconds_takes_a_segment_without_dates(dates: Items) {
    let body = json!({"sort": [{"d": {"numeric_type": "date_nanos"}}]});
    dates.put("f", &json!({"t": "y"}));
    dates.engine.refresh("items").unwrap();
    assert_eq!(dates.ids(&body).concat(), "abcdef");
}
