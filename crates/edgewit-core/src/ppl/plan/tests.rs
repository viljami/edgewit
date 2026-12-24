use serde_json::json;

use super::{columns, plan};
use crate::{
    mapping::{FieldType, Mappings},
    ppl::{
        field_not_found,
        parser::{Command, parse},
    },
    sql::parser::{Columns, Condition, Op},
};

fn planned(query: &str) -> super::Plan {
    plan(&parse(query).unwrap_or_else(|error| panic!("{error:?}")))
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}, "f": {"type": "float"}, "n": {"type": "long"}}}))
        .unwrap_or_default()
}

#[test]
fn leading_wheres_sort_and_head_run_as_the_search() {
    let found = planned("source=a k = 'x' | where n > 1 | sort - n | head 3 from 1 | fields k");

    assert_eq!(
        found.select.filter,
        Some(Condition::And(
            Box::new(Condition::Compare {
                field: "k".into(),
                op: Op::Eq,
                value: json!("x")
            }),
            Box::new(Condition::Compare {
                field: "n".into(),
                op: Op::Gt,
                value: json!(1)
            }),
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

    let typed = columns(&found.select, &mappings()).unwrap_or_default();

    assert_eq!(found.select.group, ["k"]);
    assert_eq!(found.rest.len(), 1);
    assert_eq!(
        typed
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
fn an_unknown_field_is_not_found() {
    let found = planned("source=a | stats avg(nope)");

    assert_eq!(
        columns(&found.select, &mappings()),
        Err(field_not_found("nope"))
    );
}
