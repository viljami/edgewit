use rstest::rstest;
use serde_json::{Value, json};

use super::{render, select};
use crate::{
    mapping::Mappings,
    sql::{SqlError, parser::select_of},
};

fn mappings() -> Mappings {
    let mappings = json!({"properties": {"n": {"type": "integer"}, "k": {"type": "keyword"}}});
    Mappings::parse(&mappings).unwrap_or_default()
}

/// The operators of `sql` from the top, and the search that the lowest one shows.
fn explained(sql: &str) -> (Vec<(String, Value)>, Value) {
    let steps = select(&select_of(sql), &mappings()).unwrap_or_else(|error| panic!("{error:?}"));
    let mut told: Vec<(String, Value)> = steps
        .into_iter()
        .map(|step| (step.name.to_owned(), step.description))
        .collect();
    let (name, scan) = told.pop().unwrap_or_default();
    assert_eq!(name, "OpenSearchIndexScan");
    let request = scan["request"].as_str().unwrap_or_default();
    let body = request
        .strip_prefix("OpenSearchQueryRequest(indexName=a, sourceBuilder=")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{request}"));
    (told, serde_json::from_str(body).unwrap_or_default())
}

fn operators(expected: &[(&str, Value)]) -> Vec<(String, Value)> {
    expected
        .iter()
        .map(|(name, told)| ((*name).to_owned(), told.clone()))
        .collect()
}

#[test]
fn what_the_search_can_do_is_one_search() {
    let (above, body) =
        explained("SELECT n, k FROM a WHERE k = 'x' ORDER BY n DESC LIMIT 5 OFFSET 2");

    assert_eq!(
        above,
        operators(&[("ProjectOperator", json!({"fields": "[n, k]"}))])
    );
    assert_eq!(
        body,
        json!({"from": 2, "size": 5, "query": {"term": {"k": "x"}},
               "sort": [{"n": {"order": "desc", "missing": "_last"}}]})
    );
}

#[test]
fn what_is_computed_on_the_rows_comes_above_the_search() {
    let (above, body) = explained(
        "SELECT n FROM a WHERE abs(n) = 1 AND k = 'x' AND n % 2 = 0 ORDER BY abs(n) DESC LIMIT 3",
    );

    let expected = operators(&[
        ("ProjectOperator", json!({"fields": "[n]"})),
        (
            "TakeOrderedOperator",
            json!({"limit": 3, "offset": 0,
                   "sortList": {"abs(n)": {"sortOrder": "DESC", "nullOrder": "NULL_LAST"}}}),
        ),
        (
            "FilterOperator",
            json!({"conditions": "and(=(abs(n), 1), =(%(n, 2), 0))"}),
        ),
    ]);
    assert_eq!(above, expected);
    assert_eq!(body["query"], json!({"term": {"k": "x"}}));
}

#[rstest]
#[case::a_number("LIMIT 4", json!([["LimitOperator", {"limit": 4, "offset": 0}]]))]
#[case::a_later_page("LIMIT 4 OFFSET 1", json!([["LimitOperator", {"limit": 4, "offset": 1}]]))]
#[case::all_but_the_first("OFFSET 1", json!([["LimitOperator", {"limit": 10_000, "offset": 1}]]))]
#[case::an_order(
    "ORDER BY abs(n)",
    json!([["SortOperator", {"sortList": {"abs(n)": {"sortOrder": "ASC", "nullOrder": "NULL_FIRST"}}}]])
)]
#[case::neither("", json!([]))]
fn rows_filtered_on_the_node_are_ordered_and_cut_there(#[case] end: &str, #[case] expected: Value) {
    let (above, _) = explained(&format!("SELECT n FROM a WHERE abs(n) = 1 {end}"));

    let ordered = &above[1..above.len() - 1];
    assert_eq!(json!(ordered), expected);
}

#[test]
fn groups_are_an_aggregation_of_the_search() {
    let (above, body) =
        explained("SELECT k, sum(n) s FROM a GROUP BY k HAVING sum(n) > 1 ORDER BY s LIMIT 3");

    let expected = operators(&[
        ("ProjectOperator", json!({"fields": "[k, sum(n)]"})),
        (
            "TakeOrderedOperator",
            json!({"limit": 3, "offset": 0,
                   "sortList": {"sum(n)": {"sortOrder": "ASC", "nullOrder": "NULL_FIRST"}}}),
        ),
        ("FilterOperator", json!({"conditions": ">(sum(n), 1)"})),
    ]);
    assert_eq!(above, expected);
    assert_eq!(
        body["aggs"]["groups"]["composite"]["sources"][0]["g0"]["terms"]["field"],
        json!("k")
    );
}

#[test]
fn groups_of_computed_rows_are_made_on_the_node() {
    let (above, body) =
        explained("SELECT upper(k), max(n) AS m FROM a WHERE abs(n) = 1 GROUP BY upper(k)");

    let expected = operators(&[
        ("ProjectOperator", json!({"fields": "[upper(k), max(n)]"})),
        (
            "AggregationOperator",
            json!({"aggregators": "[m]", "groupBy": "[upper(k)]"}),
        ),
        ("FilterOperator", json!({"conditions": "=(abs(n), 1)"})),
    ]);
    assert_eq!(above, expected);
    assert_eq!(body.get("aggs"), None);
}

#[test]
fn groups_shown_once_each_are_deduplicated() {
    let (above, _) = explained("SELECT DISTINCT k FROM a GROUP BY k, n");

    assert_eq!(
        above[1],
        (
            "DedupeOperator".to_owned(),
            json!({"dedupeList": "[k]", "allowedDuplication": 1, "keepEmpty": true, "consecutive": false})
        )
    );
}

#[test]
fn a_statement_without_an_index_has_one_row_of_nothing() {
    let steps = select(&select_of("SELECT 1"), &Mappings::default()).unwrap_or_default();

    assert_eq!(
        render(steps),
        json!({"root": {
            "name": "ProjectOperator", "description": {"fields": "[1]"},
            "children": [{"name": "ValuesOperator", "description": {"values": [[]]}, "children": []}],
        }})
    );
}

#[rstest]
#[case::joined("SELECT x.n FROM a x JOIN a y ON x.n = y.n")]
#[case::a_subquery("SELECT n FROM a WHERE n IN (SELECT n FROM a)")]
fn what_reads_several_times_is_not_explained(#[case] sql: &str) {
    assert_eq!(
        select(&select_of(sql), &mappings()),
        Err(SqlError::unsupported(
            "The explanation of a JOIN or a subquery"
        ))
    );
}

#[test]
fn a_wrong_field_is_refused_as_when_it_runs() {
    let refused = select(&select_of("SELECT nope FROM a"), &mappings());

    assert_eq!(
        refused.map_err(|error| error.details),
        Err("can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env".to_owned())
    );
}
