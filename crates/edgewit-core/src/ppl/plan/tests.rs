use rstest::rstest;
use serde_json::json;

use super::{check, plan};
use crate::{
    mapping::{FieldType, Mappings},
    ppl::{command::Command, field_not_found, parser::parse},
    sql::{
        expression::{Dialect, Expr, Join},
        grouped::Grouping,
        parser::{Columns, Op, compared},
    },
};

fn planned(query: &str) -> super::Plan {
    let query = parse(query).unwrap_or_else(|error| panic!("{error:?}"));
    plan(&query).unwrap_or_else(|error| panic!("{error:?}"))
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}, "f": {"type": "float"}, "n": {"type": "long"}}}))
        .unwrap_or_default()
}

#[test]
fn leading_wheres_sort_and_head_run_as_the_search() {
    let found =
        planned("source=a | where k = 'x' | where n > 1 | sort - n | head 3 from 1 | fields k");

    assert_eq!(
        found.select.filter,
        Some(Expr::Join(
            Join::And,
            Box::new(compared("k", Op::Eq, json!("x"))),
            Box::new(compared("n", Op::Gt, json!(1))),
        ))
    );
    assert_eq!(
        (found.select.columns, found.select.order.len()),
        (Columns::All, 1)
    );
    assert_eq!((found.select.limit, found.select.offset), (Some(3), 1));
    assert_eq!(
        found.rest,
        vec![Command::Fields {
            exclude: false,
            names: vec!["k".into()]
        }]
    );
}

#[test]
fn a_head_before_a_sort_leaves_the_sort_to_the_rows() {
    let found = planned("source=a | head 2 | sort k");

    assert_eq!(
        (
            found.select.limit,
            found.select.order.is_empty(),
            found.rest.len()
        ),
        (Some(2), true, 1)
    );
}

#[test]
fn stats_runs_grouped_with_aggregates_first_and_sums_of_floats_as_doubles() {
    let found = planned("source=a | where n > 0 | stats sum(f), count() as c by k | sort c");

    let typed = Grouping::of_index(&found.select, &mappings(), Dialect::Ppl);

    assert_eq!(found.select.group, [Expr::Field("k".to_owned())]);
    assert_eq!(found.rest.len(), 1);
    assert_eq!(
        typed
            .map(|grouping| grouping.columns)
            .unwrap_or_default()
            .iter()
            .map(|column| (column.name.as_str(), column.kind.clone()))
            .collect::<Vec<_>>(),
        [
            ("sum(f)", FieldType::Double.into()),
            ("count()", FieldType::Long.into()),
            ("k", FieldType::Keyword.into())
        ]
    );
}

#[test]
fn a_stats_after_a_head_is_of_the_rows() {
    let found = planned("source=a | where n > 0 | head 3 | stats count() by k");

    assert_eq!(
        (found.select.limit, found.select.is_grouped()),
        (Some(3), false)
    );
    assert!(matches!(found.rest.as_slice(), [Command::Stats(_)]));
}

#[rstest]
#[case::an_aggregate("stats avg(nope)")]
#[case::a_group("stats count() by nope")]
#[case::a_condition("where nope = 1")]
#[case::an_order("sort nope")]
fn an_unknown_field_is_not_found(#[case] commands: &str) {
    let found = planned(&format!("source=a | {commands}"));

    assert_eq!(
        check(&found.select, &mappings()),
        Err(field_not_found("nope"))
    );
}

/// A full-text condition is the search's from behind commands that change no more than names and order.
#[rstest]
#[case::first("where match(k, 'a') | fields n", Some(r#"match(k, "a")"#), 1)]
#[case::after_fields(
    "fields k, n | where match(k, 'a') | head 2",
    Some(r#"match(k, "a")"#),
    2
)]
#[case::renamed("rename k as z | where match(z, 'a')", Some(r#"match(k, "a")"#), 1)]
#[case::beside_another(
    "eval m = n + 1 | where m > 2 | where match(k, 'a')",
    Some(r#"match(k, "a")"#),
    2
)]
#[case::computed_beside_it(
    "eval m = n + 1 | where match(k, 'a') and m > 2",
    Some(r#"and(match(k, "a"), >(+(n, 1), 2))"#),
    1
)]
#[case::after_a_sort("sort n | where match(k, 'a')", Some(r#"match(k, "a")"#), 0)]
#[case::twice(
    "fields k | where match(k, 'a') | where match(k, 'b')",
    Some(r#"and(match(k, "a"), match(k, "b"))"#),
    1
)]
#[case::after_a_head("head 2 | where match(k, 'a')", None, 1)]
#[case::field_gone("fields n | where match(k, 'a')", None, 2)]
#[case::no_full_text("fields k | where k = 'a'", None, 2)]
fn a_full_text_condition_reaches_the_search(
    #[case] commands: &str,
    #[case] filter: Option<&str>,
    #[case] rest: usize,
) {
    let found = planned(&format!("source=a | {commands}"));

    let shown = found.select.filter.map(|filter| filter.to_string());
    assert_eq!((shown.as_deref(), found.rest.len()), (filter, rest));
}

#[test]
fn what_a_hit_has_besides_its_fields_is_known() {
    let checked = |query: &str| check(&planned(query).select, &mappings());

    assert_eq!(checked("source=a | sort _score"), Ok(()));
    assert_eq!(
        checked("source=a | sort _scores"),
        Err(field_not_found("_scores"))
    );
}

#[test]
fn the_search_turns_an_order_around() {
    let found = planned("source=a | sort n, - k | reverse | head 2");

    let order: Vec<_> = found
        .select
        .order
        .iter()
        .map(|by| (by.field.as_str(), by.ascending, by.nulls_first))
        .collect();
    assert_eq!(order, [("n", false, false), ("k", true, true)]);
    assert_eq!((found.select.limit, found.rest.len()), (Some(2), 0));
}

#[rstest]
#[case::left_out(
    "fields k | stats latest(k)",
    "Default @timestamp field not found. Please specify a time field explicitly."
)]
#[case::another("fields k | stats latest(n)", "Field [n] not found.")]
fn an_aggregate_misses_its_time(#[case] commands: &str, #[case] details: &str) {
    let query = parse(&format!("source=a | {commands}"));
    let found = query.and_then(|query| plan(&query)).err();

    let found = found.map(|error| error.details).unwrap_or_default();
    assert_eq!(found, details);
}
