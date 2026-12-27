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

/// Which rows come first where a statement searches the words of a text, and whether they have a score.
#[rstest]
#[case::by_document("k", "WHERE match(t, 'a')", (json!(["_doc"]), Value::Null))]
#[case::limited("k", "WHERE match(t, 'a') LIMIT 1", (Value::Null, Value::Null))]
#[case::weighted("k", "WHERE score(match(t, 'a'), 2)", (json!(["_doc"]), json!(true)))]
#[case::by_score("k", "WHERE match(t, 'a') ORDER BY _score DESC", (json!([{"_score": {"order": "desc"}}]), json!(true)))]
#[case::worst_first("k", "ORDER BY _score, n", (json!([{"_score": {"order": "asc"}}, {"n": {"order": "asc", "missing": "_first"}}]), json!(true)))]
#[case::by_a_field("_score", "WHERE match(t, 'a') ORDER BY n", (json!([{"n": {"order": "asc", "missing": "_first"}}]), Value::Null))]
#[case::shown("_score", "", (json!(["_doc"]), Value::Null))]
#[case::neither("k", "WHERE n = 1", (Value::Null, Value::Null))]
fn rows_have_a_score_where_it_is_asked_for(
    #[case] column: &str,
    #[case] end: &str,
    #[case] expected: (Value, Value),
) {
    let search = searched(&format!("SELECT {column} FROM a {end}"))
        .unwrap_or_else(|error| panic!("{error:?}"));

    let found = (
        search.body["sort"].clone(),
        search.body["track_scores"].clone(),
    );
    assert_eq!(found, expected);
}

#[rstest]
#[case::found("source=a | where match(t, 'a')", json!(["_score"]))]
#[case::ordered("source=a | where match(t, 'a') | sort n", json!([{"n": {"order": "asc", "missing": "_first"}}]))]
#[case::not_searched("source=a | where n = 1", Value::Null)]
fn ppl_has_the_best_first(#[case] query: &str, #[case] sort: Value) {
    let plan = crate::ppl::parser::parse(query)
        .and_then(|query| crate::ppl::plan::plan(&query))
        .and_then(|plan| search(&plan.select, &mappings(), &Context::new(Dialect::Ppl)));

    assert_eq!(plan.map(|search| search.body["sort"].clone()), Ok(sort));
}

#[test]
fn highlights_are_asked_of_the_search() {
    let search = searched("SELECT highlight(t, pre_tags='<b>', post_tags='</b>'), k, highlight('s*') FROM a WHERE match(t, 'a')")
        .map(|search| search.body["highlight"].clone());

    let fields = json!({"t": {"pre_tags": ["<b>"], "post_tags": ["</b>"]}, "s*": {}});
    assert_eq!(search, Ok(json!({"fields": fields})));
    let without = searched("SELECT k FROM a").map(|search| search.body.get("highlight").cloned());
    assert_eq!(without, Ok(None));
}
