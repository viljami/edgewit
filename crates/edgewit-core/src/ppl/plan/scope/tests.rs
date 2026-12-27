use rstest::rstest;

use super::Scope;
use crate::{
    ppl::{command::Command, field_not_found, parser::parse, plan::plan},
    sql::{SqlError, parser::Select},
};

/// The statement of a query with a `stats`, if the search counts its groups, without the names of its columns.
fn counted(commands: &str) -> Result<Option<Select>, SqlError> {
    let query =
        parse(&format!("source=a | {commands}")).unwrap_or_else(|error| panic!("{error:?}"));
    let select = plan(&query)?.select;
    Ok(select.is_grouped().then_some(select))
}

#[rstest]
#[case::a_field_set(
    "eval u = upper(k) | stats count() as c by u",
    "stats count() as c by u"
)]
#[case::set_from_one_set(
    "eval u = upper(k) | eval u = lower(u) | where u = 'a' | stats max(n) as m",
    "where lower(upper(k)) = 'a' | stats max(n) as m"
)]
#[case::renamed(
    "rename n as x | where x > 1 | stats sum(x) as s",
    "where n > 1 | stats sum(n) as s"
)]
#[case::fields_kept("fields n, k | stats sum(n) as s", "stats sum(n) as s")]
fn names_stand_for_what_the_index_has(#[case] commands: &str, #[case] same: &str) {
    let found = counted(commands).unwrap_or_default().unwrap_or_default();
    let expected = counted(same).unwrap_or_default().unwrap_or_default();

    let shown = |select: &Select| format!("{:?} {:?}", select.filter, select.having);
    assert_eq!(shown(&found), shown(&expected));
    let mut aggregates = (Vec::new(), Vec::new());
    for (select, aggregates) in [(&found, &mut aggregates.0), (&expected, &mut aggregates.1)] {
        if let crate::sql::parser::Columns::Named(columns) = &select.columns {
            for column in columns {
                column.item.expr().aggregates(aggregates);
            }
        }
    }
    assert_eq!(aggregates.0, aggregates.1);
    assert!(!aggregates.0.is_empty());
}

#[test]
fn a_group_by_a_field_that_was_set_is_by_its_expression() {
    let found = counted("eval u = upper(k) | stats count() by u").unwrap_or_default();

    let group = found.map(|select| format!("{:?}", select.group));
    assert_eq!(group.as_deref(), Some(r#"[Call("upper", [Field("k")])]"#));
}

#[rstest]
#[case::dropped("fields k | stats sum(n)", "n")]
#[case::renamed("rename n as x | stats sum(n)", "n")]
#[case::renamed_after_it_was_kept("fields n | rename n as x | where n > 1 | stats count()", "n")]
fn a_field_that_is_gone_is_not_found(#[case] commands: &str, #[case] name: &str) {
    assert_eq!(counted(commands), Err(field_not_found(name)));
}

#[rstest]
#[case::a_head("head 2 | stats count()")]
#[case::fields_dropped("fields - k | stats count()")]
#[case::fields_by_pattern("fields n* | stats count()")]
#[case::renamed_by_pattern("rename n* as x* | stats count()")]
#[case::a_stats_after_a_dedup("dedup k | stats count()")]
fn other_commands_leave_the_stats_to_the_rows(#[case] commands: &str) {
    assert_eq!(counted(commands), Ok(None));
}

#[test]
fn an_expression_that_doubles_each_time_does_not_grow_without_end() {
    let mut scope = Scope::default();
    let doubled = |from: usize| {
        let query = parse(&format!(
            "source=a | eval a{} = a{from} + a{from}",
            from + 1
        ));
        query.map(|query| query.commands).unwrap_or_default()
    };

    let steps = (0..60)
        .take_while(|step| {
            let commands: Vec<Command> = doubled(*step);
            commands
                .iter()
                .all(|command| scope.follow(command) == Ok(true))
        })
        .count();

    assert_eq!(steps, 6);
}
