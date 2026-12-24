use rstest::rstest;
use serde_json::{Value, json};

use super::Scan;
use crate::{
    mapping::Mappings,
    sql::{
        dsl::search,
        expression::{Context, Dialect},
        parser::select_of,
    },
};

const CONTEXT: Context = Context {
    dialect: Dialect::Sql,
    now: jiff::civil::date(2026, 12, 24).at(12, 23, 29, 0),
};

/// The scan for the end of `SELECT n FROM a …`, and the body of its pages.
fn scan(end: &str) -> (Scan, Value) {
    let mappings = json!({"properties": {"n": {"type": "long"}, "k": {"type": "keyword"}}});
    let mappings = Mappings::parse(&mappings).unwrap_or_default();
    let select = select_of(&format!("SELECT n FROM a {end}"));
    let search = search(&select, &mappings, &CONTEXT).unwrap_or_else(|error| panic!("{error:?}"));
    Scan::new(search, &select)
}

/// The numbers of the rows for hits with `numbers` that come in pages of 3, and how many pages were read.
fn rows(end: &str, numbers: &[i64]) -> (Vec<Value>, usize) {
    let (mut scan, _) = scan(end);
    let mut pages = 0;
    for page in numbers.chunks(3) {
        if scan.is_done() {
            break;
        }
        pages += 1;
        let page = page.iter().map(|n| json!({"n": n})).collect();
        assert_eq!(scan.add(page, &CONTEXT), Ok(()));
    }
    let rows = scan.finish().into_iter();
    (rows.map(|row| row["n"].clone()).collect(), pages)
}

#[rstest]
#[case::in_no_order("WHERE abs(n) > 1", json!({"query": {"match_all": {}}, "sort": ["_doc"]}))]
#[case::in_the_order_of_a_field("WHERE abs(n) > 1 ORDER BY k LIMIT 3", json!({
    "query": {"match_all": {}}, "sort": [{"k": {"order": "asc", "missing": "_first"}}],
}))]
#[case::in_a_computed_order("ORDER BY abs(n)", json!({"query": {"match_all": {}}, "sort": ["_doc"]}))]
fn a_page_has_a_thousand_hits(#[case] end: &str, #[case] mut expected: Value) {
    expected["size"] = json!(1_000);
    expected["track_total_hits"] = json!(true);

    assert_eq!(scan(end).1, expected);
}

const NUMBERS: [i64; 9] = [1, -5, 3, -4, 2, 5, 0, -2, 4];

#[rstest]
#[case::all_that_meet_it("WHERE abs(n) > 3", json!([-5, -4, 5, 4]), 3)]
#[case::enough_for_the_limit("WHERE abs(n) > 3 LIMIT 2", json!([-5, -4]), 2)]
#[case::and_for_the_offset("WHERE abs(n) > 3 LIMIT 2 OFFSET 1", json!([-4, 5]), 2)]
#[case::none_asked_for("WHERE abs(n) > 3 LIMIT 0", json!([]), 0)]
#[case::past_the_window("WHERE abs(n) > 3 OFFSET 10000", json!([]), 0)]
#[case::equal_ones_as_they_come("ORDER BY abs(n) DESC", json!([-5, 5, -4, 4, 3, 2, -2, 1, 0]), 3)]
#[case::the_first_of_an_order("ORDER BY abs(n) LIMIT 2", json!([0, 1]), 3)]
#[case::those_after_the_first("ORDER BY abs(n) LIMIT 2 OFFSET 2", json!([2, -2]), 3)]
#[case::by_two("ORDER BY abs(n) DESC, n LIMIT 4", json!([-5, 5, -4, 4]), 3)]
fn the_rows_are_those_asked_for(#[case] end: &str, #[case] expected: Value, #[case] pages: usize) {
    let (rows, read) = rows(end, &NUMBERS);

    assert_eq!((Value::from(rows), read), (expected, pages));
}

#[test]
fn a_scan_keeps_no_more_hits_than_it_may_answer() {
    let (mut scan, _) = scan("ORDER BY abs(n) LIMIT 2");

    for n in 0..100 {
        assert_eq!(scan.add(vec![json!({"n": n})], &CONTEXT), Ok(()));
        assert!(scan.kept.len() <= 4);
    }
}
