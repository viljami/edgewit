use rstest::rstest;
use serde_json::{Value, json};

use super::steps;
use crate::{
    mapping::Mappings,
    ppl::{parser::parse, plan::plan},
    sql::SqlError,
};

fn mappings() -> Mappings {
    let mappings = json!({"properties": {"n": {"type": "integer"}, "k": {"type": "keyword"}}});
    Mappings::parse(&mappings).unwrap_or_default()
}

fn explained(query: &str) -> Result<Vec<(&'static str, Value)>, SqlError> {
    let plan = plan(&parse(query)?)?;
    let steps = steps(&plan, &mappings())?;
    Ok(steps
        .into_iter()
        .map(|step| (step.name, step.description))
        .collect())
}

/// The operators between the columns of the answer and the search.
fn between(commands: &str) -> Value {
    let steps = explained(&format!("source=a | eval m = n + 1 | {commands}"))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let names: Vec<&str> = steps.iter().map(|(name, _)| *name).collect();
    assert_eq!(names.first(), Some(&"ProjectOperator"));
    // The lowest two are the `eval` and the search.
    assert_eq!(
        names[names.len() - 2..],
        ["OpenSearchEvalOperator", "OpenSearchIndexScan"]
    );
    json!(steps[1..steps.len() - 2])
}

#[rstest]
#[case::filtered("where m > 1", json!([["FilterOperator", {"conditions": ">(m, 1)"}]]))]
#[case::removed("fields - n", json!([["RemoveOperator", {"removeList": "[n]"}]]))]
#[case::renamed("rename n as x", json!([["RenameOperator", {"mapping": {"n": "x"}}]]))]
#[case::turned_around("where m > 1 | reverse", json!([["ReverseOperator", {}], ["FilterOperator", {"conditions": ">(m, 1)"}]]))]
#[case::beside_the_rows(
    "eventstats sum(m) as s by k",
    json!([["WindowOperator", {"function": ["s"], "partitionBy": "[k]"}]])
)]
#[case::with_those_before(
    "streamstats window=2 current=false sum(m) as s by k",
    json!([["WindowOperator", {"function": ["s"], "partitionBy": "[k]", "window": 2, "current": false}]])
)]
#[case::in_ranges("bin m span=5 as x", json!([["BinOperator", {"field": "m", "alias": "x", "width": "span=5"}]]))]
#[case::in_wider_ranges("bin m minspan=5", json!([["BinOperator", {"field": "m", "alias": "m", "width": "minspan=5"}]]))]
#[case::in_some_ranges("bin m bins=5", json!([["BinOperator", {"field": "m", "alias": "m", "width": "bins=5"}]]))]
#[case::between_ends("bin m start=1", json!([["BinOperator", {"field": "m", "alias": "m", "width": "start=1"}]]))]
#[case::apart("mvexpand k", json!([["ExpandOperator", {"field": "k", "alias": "k"}]]))]
#[case::combined("mvcombine k", json!([["CombineOperator", {"field": "k"}]]))]
#[case::in_lines("mvcombine k | nomv k", json!([["LinesOperator", {"field": "k"}], ["CombineOperator", {"field": "k"}]]))]
#[case::found("regex k != 'a'", json!([["RegexOperator", {"field": "k", "pattern": "a", "negated": true}]]))]
#[case::parsed(
    "parse k '(?<x>.)'",
    json!([["ParseOperator", {"method": "regex", "field": "k", "pattern": "(?<x>.)"}]])
)]
#[case::grokked(
    "grok k '%{WORD:x}'",
    json!([["ParseOperator", {"method": "grok", "field": "k", "pattern": "%{WORD:x}"}]])
)]
#[case::changed(
    "rex field=k mode=sed 's/a/b/'",
    json!([["RexOperator", {"mode": "sed", "field": "k", "pattern": "s/a/b/"}]])
)]
#[case::replaced(
    "replace 'a' with 'b' in k",
    json!([["ReplaceOperator", {"replacements": {"a": "b"}, "fields": "[k]"}]])
)]
#[case::filled("fields m | fillnull with 0", json!([["FillNullOperator", {"value": "0"}], ["ProjectOperator", {"fields": "[m]"}]]))]
#[case::filled_one_by_one("fillnull using m = 0", json!([["FillNullOperator", {"values": {"m": "0"}}]]))]
#[case::smoothed(
    "trendline wma(2, m) as t",
    json!([["TrendlineOperator", {"computations": [
        {"computationType": "wma", "numberOfDataPoints": 2, "dataField": "m", "alias": "t"},
    ]}]])
)]
#[case::added_up(
    "addtotals m",
    json!([["TotalsOperator", {"row": "Total", "column": false, "fields": "[m]"}]])
)]
#[case::flat("flatten k", json!([["FlattenOperator", {"field": "k"}]]))]
#[case::turned("transpose 2", json!([["TransposeOperator", {"rows": 2, "columnName": "column"}]]))]
#[case::ordered(
    "sort - m, k",
    json!([["SortOperator", {"sortList": {
        "k": {"sortOrder": "ASC", "nullOrder": "NULL_FIRST"}, "m": {"sortOrder": "DESC", "nullOrder": "NULL_LAST"},
    }}]])
)]
#[case::the_first_in_an_order(
    "sort m | head 3 from 1",
    json!([["TakeOrderedOperator", {
        "limit": 3, "offset": 1, "sortList": {"m": {"sortOrder": "ASC", "nullOrder": "NULL_FIRST"}},
    }]])
)]
#[case::the_first("head 3", json!([["LimitOperator", {"limit": 3, "offset": 0}]]))]
#[case::grouped(
    "head 5 | stats sum(m), avg(n) as a by k",
    json!([
        ["AggregationOperator", {"aggregators": "[sum(m), a]", "groupBy": "[k]"}],
        ["LimitOperator", {"limit": 5, "offset": 0}],
    ])
)]
#[case::once_each(
    "dedup 2 k keepempty=true",
    json!([["DedupeOperator", {
        "dedupeList": "[k]", "allowedDuplication": 2, "keepEmpty": true, "consecutive": false,
    }]])
)]
#[case::most_often(
    "top 2 m by k",
    json!([["RareTopNOperator", {"commandType": "TOP", "noOfResults": 2, "fields": "[m]", "groupBy": "[k]"}]])
)]
#[case::least_often(
    "rare m",
    json!([["RareTopNOperator", {"commandType": "RARE", "noOfResults": 10, "fields": "[m]", "groupBy": "[]"}]])
)]
#[case::last_columns("where m > 1 | fields k", json!([["FilterOperator", {"conditions": ">(m, 1)"}]]))]
#[case::columns_on_the_way(
    "fields k, m | where m > 1",
    json!([["FilterOperator", {"conditions": ">(m, 1)"}], ["ProjectOperator", {"fields": "[k, m]"}]])
)]
fn each_command_behind_the_search_is_an_operator(#[case] commands: &str, #[case] expected: Value) {
    assert_eq!(between(commands), expected);
}

#[test]
fn the_first_commands_are_the_search() {
    let steps = explained("source=a | where k = 'x' | sort - n | head 2 | fields n");

    assert_eq!(
        steps,
        Ok(vec![
            ("ProjectOperator", json!({"fields": "[n]"})),
            (
                "OpenSearchIndexScan",
                json!({"request": "OpenSearchQueryRequest(indexName=a, sourceBuilder={\"from\":0,\"query\":\
                                   {\"term\":{\"k\":\"x\"}},\"size\":2,\"sort\":[{\"n\":{\"missing\":\"_last\",\
                                   \"order\":\"desc\"}}]})"}),
            ),
        ])
    );
}

#[rstest]
#[case::computed("eval m = n + 1", "[n, k, m]", json!({"m": "+(n, 1)"}))]
#[case::replaced("eval n = 'x'", "[k, n]", json!({"n": "\"x\""}))]
fn all_columns_are_shown_by_name(
    #[case] command: &str,
    #[case] fields: &str,
    #[case] expressions: Value,
) {
    let steps = explained(&format!("source=a | {command}")).unwrap_or_default();

    assert_eq!(steps[0], ("ProjectOperator", json!({ "fields": fields })));
    assert_eq!(
        steps[1],
        (
            "OpenSearchEvalOperator",
            json!({ "expressions": expressions })
        )
    );
}

#[test]
fn groups_of_the_first_commands_are_an_aggregation_of_the_search() {
    let steps = explained("source=a | stats count() as c by k | where c > 1").unwrap_or_default();

    let names: Vec<&str> = steps.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        ["ProjectOperator", "FilterOperator", "OpenSearchIndexScan"]
    );
    assert_eq!(steps[0].1, json!({"fields": "[c, k]"}));
    assert!(
        steps[2].1["request"]
            .as_str()
            .is_some_and(|text| text.contains("\"aggs\""))
    );
}

#[test]
fn a_wrong_field_is_refused_as_when_it_runs() {
    let refused = explained("source=a | eval m = 1 | where nope = 1");

    assert_eq!(
        refused.map_err(|error| error.details),
        Err("Field [nope] not found.".to_owned())
    );
}

#[test]
fn a_chart_is_counted_by_the_search() {
    let steps = explained("source=a | chart limit=2 count() over n by k").unwrap_or_default();

    let names: Vec<&str> = steps.iter().map(|(name, _)| *name).collect();
    let chart = steps.iter().find(|(name, _)| *name == "ChartOperator");
    assert_eq!(
        names,
        [
            "ProjectOperator",
            "ChartOperator",
            "FilterOperator",
            "OpenSearchIndexScan"
        ]
    );
    assert_eq!(
        chart.map(|(_, about)| about),
        Some(&json!({"limit": 2, "other": "OTHER"}))
    );
}
