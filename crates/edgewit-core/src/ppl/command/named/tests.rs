use rstest::rstest;

use crate::{
    mapping::Mappings,
    ppl::{
        command::Command,
        parser::{Query, parse},
        plan::unqualified,
    },
    sql::{expression::Expr, parser::Columns},
};

fn parsed(query: &str) -> Query {
    parse(query).unwrap_or_else(|error| panic!("{error:?}"))
}

#[rstest]
#[case::a_condition("where b.k = 'x' and n > 1", "where k = 'x' and n > 1")]
#[case::columns("fields b.k, b.n", "fields k, n")]
#[case::dropped("fields - b.k", "fields - k")]
#[case::an_order("sort - b.n, num(b.k)", "sort - n, num(k)")]
#[case::a_computed_field("eval x = b.n + 1", "eval x = n + 1")]
#[case::a_new_name("rename b.k as b.n", "rename k as b.n")]
#[case::duplicates("dedup 2 b.k", "dedup 2 k")]
#[case::common_values("top 1 b.k by b.n", "top 1 k by n")]
#[case::a_pattern("regex b.k = 'x'", "regex k = 'x'")]
#[case::a_text("parse b.k '(?<x>.)'", "parse k '(?<x>.)'")]
#[case::groups_of_a_text("rex field=b.k '(?<x>.)'", "rex field=k '(?<x>.)'")]
#[case::replaced("replace 'x' with 'y' in b.k", "replace 'x' with 'y' in k")]
#[case::filled("fillnull with b.n in b.n", "fillnull with n in n")]
#[case::filled_everywhere("fillnull with b.n", "fillnull with n")]
#[case::a_trend(
    "trendline sort b.n sma(2, b.n) as x",
    "trendline sort n sma(2, n) as x"
)]
#[case::totals("addtotals b.n", "addtotals n")]
#[case::an_object("flatten b.o", "flatten o")]
#[case::not_a_field("where b.zz = 1", "where b.zz = 1")]
#[case::another_table("where c.k = 1", "where c.k = 1")]
fn a_name_may_have_its_table(#[case] commands: &str, #[case] expected: &str) {
    let mappings = Mappings::parse(&serde_json::json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "o": {"properties": {"x": {"type": "long"}}},
    }}))
    .unwrap_or_default();

    let of_alias = unqualified(parsed(&format!("source=a as b | {commands}")), &mappings);
    let of_index = unqualified(parsed(&format!("source=b | {commands}")), &mappings);

    let expected = parsed(&format!("source=b | {expected}")).commands;
    assert_eq!(
        (of_alias.commands, of_index.commands),
        (expected.clone(), expected)
    );
}

#[test]
fn groups_are_still_called_as_written() {
    let mappings = Mappings::parse(&serde_json::json!({"properties": {"k": {"type": "keyword"}}}))
        .unwrap_or_default();

    let found = unqualified(
        parsed("source=b b.k = 'x' | stats count(b.k) by b.k"),
        &mappings,
    );

    let [Command::Stats(select)] = found.commands.as_slice() else {
        panic!("{:?}", found.commands);
    };
    let Columns::Named(columns) = &select.columns else {
        panic!("{:?}", select.columns);
    };
    let read: Vec<_> = columns
        .iter()
        .map(|column| (column.name(), column.item.expr().to_string()))
        .collect();
    assert_eq!(
        found.filter,
        unqualified(parsed("source=b k = 'x'"), &mappings).filter
    );
    assert_eq!(
        (read, select.group.as_slice()),
        (
            vec![
                ("count(b.k)", "count(k)".to_owned()),
                ("b.k", "k".to_owned())
            ],
            [Expr::Field("k".to_owned())].as_slice()
        )
    );
}

#[test]
fn names_after_another_search_are_left_to_the_table() {
    let mappings = Mappings::parse(&serde_json::json!({"properties": {"k": {"type": "keyword"}}}))
        .unwrap_or_default();
    let query = parsed("source=b | join left=x right=b on x.k = b.k c | fields b.k");

    assert_eq!(unqualified(query.clone(), &mappings), query);
}
