use rstest::rstest;
use serde_json::{Value, json};

use super::{Search, search};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Context, Dialect},
        parser::select_of,
    },
};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "t": {"type": "text"},
        "s": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap_or_default()
}

fn searched(sql: &str) -> Result<Search, SqlError> {
    search(&select_of(sql), &mappings(), &Context::new(Dialect::Sql))
}

#[test]
fn order_limit_and_offset_become_sort_size_and_from() {
    let search = searched("SELECT k FROM a ORDER BY n DESC, s LIMIT 5 OFFSET 2")
        .unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(
        search.body,
        json!({"query": {"match_all": {}}, "from": 2, "size": 5, "sort": [
            {"n": {"order": "desc", "missing": "_last"}},
            {"s.raw": {"order": "asc", "missing": "_first"}},
        ]})
    );
    assert!(search.is_whole());
}

/// `max_result_window` holds for the rows skipped and those shown together.
#[rstest]
#[case::no_limit("", (0, 10_000))]
#[case::a_limit_above(" LIMIT 20000", (0, 10_000))]
#[case::an_offset(" LIMIT 10000 OFFSET 9000", (9_000, 1_000))]
#[case::an_offset_above(" LIMIT 5 OFFSET 10001", (10_001, 0))]
fn a_search_ends_at_the_result_window(#[case] end: &str, #[case] expected: (u64, u64)) {
    let body = searched(&format!("SELECT k FROM a{end}")).map(|search| search.body);

    assert_eq!(
        body.map(|body| (body["from"].as_u64(), body["size"].as_u64())),
        Ok((Some(expected.0), Some(expected.1)))
    );
}

/// The search neither sorts nor cuts the hits off then: which come first is not known yet.
#[rstest]
#[case::a_condition("SELECT k FROM a WHERE abs(n) > 1 ORDER BY n LIMIT 5", (1, 0), json!({
    "query": {"match_all": {}}, "sort": [{"n": {"order": "asc", "missing": "_first"}}],
}))]
#[case::one_order_of_two("SELECT k FROM a WHERE n > 1 ORDER BY n, abs(n) LIMIT 5", (0, 2), json!({
    "query": {"range": {"n": {"gt": 1}}},
}))]
fn what_is_computed_is_left_for_the_hits(
    #[case] sql: &str,
    #[case] (rest, order): (usize, usize),
    #[case] body: Value,
) {
    let search = searched(sql).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(search.body, body);
    assert_eq!((search.rest.len(), search.order.len()), (rest, order));
    assert!(!search.is_whole());
}

#[rstest]
#[case::unknown(
    "SELECT k FROM a WHERE zz = 1",
    "can't resolve Symbol(namespace=FIELD_NAME, name=zz) in type env"
)]
#[case::text_order(
    "SELECT k FROM a ORDER BY t",
    "An order by the text field [t] is not supported by Edgewit yet"
)]
fn fields_that_do_not_fit_are_refused(#[case] sql: &str, #[case] expected: &str) {
    assert_eq!(
        searched(sql).map_err(|error| error.details),
        Err(expected.to_owned())
    );
}
