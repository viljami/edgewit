use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Context, Dialect},
        join::{Join, Rows, Schema},
        parser::{Select, Source, select_of},
        rows::Column,
    },
};

/// Eight people, two of them with a team or a pay that is not known.
fn people() -> (Schema, Vec<Vec<Value>>) {
    let columns = [
        ("id", FieldType::Integer),
        ("team", FieldType::Keyword),
        ("pay", FieldType::Long),
        ("d", FieldType::Double),
    ];
    let named = |(name, kind): (&str, FieldType)| (name.to_owned(), kind.into());
    let rows = json!([
        [1, "red", 50, 1.5],
        [2, "red", 30, 2.5],
        [3, "blue", 30, null],
        [4, "red", 50, 0.5],
        [5, "blue", null, 4.0],
        [6, null, 20, 1.0],
        [7, "blue", 70, 1.0],
        [8, "red", null, null]
    ]);
    (
        Schema::Rows(columns.into_iter().map(named).collect()),
        serde_json::from_value(rows).unwrap_or_default(),
    )
}

/// The columns and the rows of the answer to `sql`, which reads the people, also through a `SELECT` with groups.
fn answer(sql: &str) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
    let mut select = select_of(sql);
    let mut around = Vec::new();
    while let Source::Select(inner) = &select.tables[0].source {
        let inner = (**inner).clone();
        around.push(std::mem::replace(&mut select, inner));
        if !select.index.is_empty() {
            select = select.as_table();
        }
    }
    let on = |select: &Select, (schema, rows)| {
        let join = Join::new(select, vec![schema], (Context::new(Dialect::Sql), 100))?;
        join.answer(join.matched(Rows::default(), rows)?)
    };
    let (mut columns, mut rows) = on(&select, people())?;
    while let Some(outer) = around.pop() {
        let name = |column: Column| (column.alias.unwrap_or(column.name), column.kind);
        let schema = Schema::Rows(columns.into_iter().map(name).collect());
        (columns, rows) = on(&outer, (schema, rows))?;
    }
    Ok((columns, rows))
}

fn rows(sql: &str) -> Value {
    match answer(sql) {
        Ok((_, rows)) => json!(rows),
        Err(error) => panic!("{sql}: {error:?}"),
    }
}

#[rstest]
#[case::row_number("ROW_NUMBER() OVER (ORDER BY pay DESC)", json!([[7, 1], [1, 2], [4, 3], [2, 4], [3, 5], [6, 6], [5, 7], [8, 8]]))]
#[case::rank("RANK() OVER (ORDER BY pay)", json!([[5, 1], [8, 1], [6, 3], [2, 4], [3, 4], [1, 6], [4, 6], [7, 8]]))]
#[case::dense_rank("DENSE_RANK() OVER (ORDER BY pay)", json!([[5, 1], [8, 1], [6, 2], [2, 3], [3, 3], [1, 4], [4, 4], [7, 5]]))]
#[case::parts("RANK() OVER (PARTITION BY team ORDER BY pay)", json!([[6, 1], [5, 1], [3, 2], [7, 3], [8, 1], [2, 2], [1, 3], [4, 3]]))]
#[case::parts_without_order("ROW_NUMBER() OVER (PARTITION BY team)", json!([[6, 1], [3, 1], [5, 2], [7, 3], [1, 1], [2, 2], [4, 3], [8, 4]]))]
#[case::parts_of_a_condition("ROW_NUMBER() OVER (PARTITION BY pay > 30 ORDER BY id)", json!([[5, 1], [8, 2], [2, 1], [3, 2], [6, 3], [1, 1], [4, 2], [7, 3]]))]
#[case::rank_without_order("RANK() OVER ()", json!([[1, 1], [2, 1], [3, 1], [4, 1], [5, 1], [6, 1], [7, 1], [8, 1]]))]
#[case::nulls_last("RANK() OVER (ORDER BY pay ASC NULLS LAST, id DESC)", json!([[6, 1], [3, 2], [2, 3], [4, 4], [1, 5], [7, 6], [8, 7], [5, 8]]))]
#[case::nulls_first("RANK() OVER (ORDER BY pay DESC NULLS FIRST)", json!([[5, 1], [8, 1], [7, 3], [1, 4], [4, 4], [2, 6], [3, 6], [6, 8]]))]
#[case::sum_up_to("SUM(pay) OVER (ORDER BY pay)", json!([[5, null], [8, null], [6, 20], [2, 80], [3, 80], [1, 180], [4, 180], [7, 250]]))]
#[case::sum_of_parts("SUM(pay) OVER (PARTITION BY team)", json!([[6, 20], [3, 100], [5, 100], [7, 100], [1, 130], [2, 130], [4, 130], [8, 130]]))]
#[case::count_different("COUNT(DISTINCT pay) OVER (ORDER BY pay)", json!([[5, 0], [8, 0], [6, 1], [2, 2], [3, 2], [1, 3], [4, 3], [7, 4]]))]
#[case::greatest("MAX(d) OVER (PARTITION BY team ORDER BY id)", json!([[6, 1.0], [3, null], [5, 4.0], [7, 4.0], [1, 1.5], [2, 2.5], [4, 2.5], [8, 2.5]]))]
#[case::variance_of_one_row("VAR_SAMP(d) OVER (PARTITION BY team ORDER BY id)", json!([[6, 0.0], [3, null], [5, 0.0], [7, 4.5], [1, 0.0], [2, 0.5], [4, 1.0], [8, 1.0]]))]
#[case::computed("ROW_NUMBER() OVER (ORDER BY id) * 10", json!([[1, 10], [2, 20], [3, 30], [4, 40], [5, 50], [6, 60], [7, 70], [8, 80]]))]
fn a_window_gives_a_value_for_each_row(#[case] window: &str, #[case] expected: Value) {
    assert_eq!(rows(&format!("SELECT id, {window} FROM people")), expected);
}

#[rstest]
#[case::the_last_window_orders(
    "SELECT id, RANK() OVER (ORDER BY id) AS a, RANK() OVER (ORDER BY pay, id) AS b FROM people WHERE id < 4",
    json!([[2, 2, 1], [3, 3, 2], [1, 1, 3]])
)]
#[case::before_the_order_and_the_limit(
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS r FROM people ORDER BY id DESC LIMIT 2 OFFSET 1",
    json!([[7, 7], [6, 6]])
)]
#[case::of_all_rows_with_a_limit("SELECT id, COUNT(*) OVER () AS r FROM people LIMIT 1", json!([[1, 8]]))]
#[case::ordered_by_its_alias(
    "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS r FROM people WHERE pay > 20 ORDER BY r DESC LIMIT 2",
    json!([[7, 5], [4, 4]])
)]
#[case::only_in_the_order("SELECT id FROM people ORDER BY RANK() OVER (ORDER BY id DESC) LIMIT 2", json!([[8], [7]]))]
#[case::different_values(
    "SELECT DISTINCT DENSE_RANK() OVER (ORDER BY team) AS r FROM people",
    json!([[1], [2], [3]])
)]
#[case::beside_all_fields(
    "SELECT *, ROW_NUMBER() OVER (ORDER BY id) FROM people LIMIT 1",
    json!([[1, "red", 50, 1.5, 1]])
)]
#[case::of_groups(
    "SELECT team, SUM(pay) AS s, RANK() OVER (ORDER BY SUM(pay) DESC) AS r FROM people GROUP BY team",
    json!([["red", 130, 1], ["blue", 100, 2], [null, 20, 3]])
)]
#[case::a_sum_of_sums(
    "SELECT team, SUM(SUM(pay)) OVER (ORDER BY team) AS r FROM people GROUP BY team",
    json!([[null, 20], ["blue", 120], ["red", 250]])
)]
#[case::of_groups_with_a_condition(
    "SELECT team, COUNT(*) + 1 AS c, ROW_NUMBER() OVER (ORDER BY team) AS r FROM people GROUP BY team HAVING c > 2 \
     ORDER BY team DESC LIMIT 1",
    json!([["red", 5, 2]])
)]
#[case::of_one_group("SELECT SUM(pay), RANK() OVER (ORDER BY SUM(pay)) AS r FROM people", json!([[250, 1]]))]
#[case::of_groups_without_an_aggregate(
    "SELECT team, RANK() OVER (ORDER BY team) AS r FROM people GROUP BY team",
    json!([[null, 1], ["blue", 2], ["red", 3]])
)]
#[case::of_no_group("SELECT COUNT(*) OVER () AS r FROM people HAVING COUNT(*) > 100", json!([]))]
#[case::of_groups_before_the_different_values(
    "SELECT DISTINCT COUNT(*) OVER () AS r, COUNT(*) AS c FROM people GROUP BY pay ORDER BY c",
    json!([[5, 1], [5, 2]])
)]
#[case::of_groups_before_the_offset(
    "SELECT team, COUNT(*) OVER () AS r FROM people GROUP BY team ORDER BY team LIMIT 1 OFFSET 1",
    json!([["blue", 3]])
)]
#[case::only_in_the_order_of_groups(
    "SELECT team FROM people GROUP BY team ORDER BY RANK() OVER (ORDER BY SUM(pay) DESC) LIMIT 1",
    json!([["red"]])
)]
#[case::of_no_rows("SELECT RANK() OVER (ORDER BY id) FROM people WHERE id > 100", json!([]))]
fn a_statement_reads_its_windows(#[case] sql: &str, #[case] expected: Value) {
    assert_eq!(rows(sql), expected, "{sql}");
}

#[test]
fn whole_numbers_beyond_a_double_are_told_apart() {
    let window = "RANK() OVER (ORDER BY 9007199254740992 + id)";
    let sql = format!("SELECT {window} FROM people WHERE id < 4");

    assert_eq!(rows(&sql), json!([[1], [2], [3]]));
}

#[test]
fn the_columns_have_types_and_the_names_as_written() {
    let sql = "SELECT rank() over(order by id), COUNT(*) OVER () AS c, SUM(pay) OVER (), AVG(pay) OVER (), \
               max(team) over () FROM people";
    let (columns, _) = answer(sql).expect("an answer");

    let named: Vec<_> = columns
        .iter()
        .map(|column| {
            let alias = column.alias.as_deref();
            (column.name.as_str(), alias, column.kind.name())
        })
        .collect();
    assert_eq!(
        named,
        [
            ("rank() over(order by id)", None, "integer"),
            ("COUNT(*) OVER ()", Some("c"), "long"),
            ("SUM(pay) OVER ()", None, "long"),
            ("AVG(pay) OVER ()", None, "double"),
            ("max(team) over ()", None, "keyword"),
        ]
    );
}

#[rstest]
#[case::unknown_order(
    "RANK() OVER (ORDER BY nope)",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::unknown_part(
    "RANK() OVER (PARTITION BY nope)",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::text_sum(
    "SUM(team) OVER ()",
    "sum function expected {[INTEGER],[LONG],[FLOAT],[DOUBLE]}, but got [STRING]"
)]
fn a_window_is_checked(#[case] window: &str, #[case] expected: &str) {
    let refused = answer(&format!("SELECT {window} FROM people")).expect_err("a mistake");

    assert_eq!(refused.details, expected);
}
