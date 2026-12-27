mod index;
mod kept;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Join, Rows, Schema};
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Context, Dialect},
        parser::select_of,
        rows::Column,
    },
};

/// The most rows of an answer in these tests.
const MOST: u64 = 100;

fn columns(columns: &[(&str, FieldType)]) -> Schema {
    let named = |(name, kind): &(&str, FieldType)| ((*name).to_owned(), kind.clone().into());
    Schema::Rows(columns.iter().map(named).collect())
}

/// People, each with the code of a department.
fn emp() -> (Schema, Value) {
    (
        columns(&[
            ("name", FieldType::Keyword),
            ("dept", FieldType::Keyword),
            ("pay", FieldType::Long),
        ]),
        json!([
            ["ann", "a", 10],
            ["bob", "b", 20],
            ["cat", "a", 30],
            ["dan", null, 5],
            ["eve", "x", null]
        ]),
    )
}

/// Departments.
fn dep() -> (Schema, Value) {
    (
        columns(&[
            ("code", FieldType::Keyword),
            ("title", FieldType::Keyword),
            ("name", FieldType::Keyword),
            ("budget", FieldType::Double),
        ]),
        json!([
            ["a", "Alpha", "A", 10.0],
            ["b", "Beta", "B", 200.0],
            ["g", "Gamma", "G", null],
            [null, "None", "N", 1.0]
        ]),
    )
}

/// Who has which role.
fn job() -> (Schema, Value) {
    (
        columns(&[("who", FieldType::Keyword), ("role", FieldType::Keyword)]),
        json!([["ann", "dev"], ["ann", "ops"], ["cat", "dev"]]),
    )
}

fn rows_of(value: &Value) -> Vec<Vec<Value>> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// The names, with their aliases, and the rows of the answer to `sql` on `tables`.
fn answer(sql: &str, tables: Vec<(Schema, Value)>) -> Result<(Vec<String>, Value), SqlError> {
    let (schemas, rows): (Vec<_>, Vec<_>) = tables.into_iter().unzip();
    let join = Join::new(&select_of(sql), schemas, (Context::new(Dialect::Sql), MOST))?;
    let mut matched = Rows::default();
    for next in rows {
        matched = join.matched(matched, rows_of(&next))?;
    }
    let (columns, rows) = join.answer(matched)?;
    let title = |column: Column| match column.alias {
        Some(alias) => format!("{} AS {alias}", column.name),
        None => column.name,
    };
    let names = columns.into_iter().map(title).collect();
    Ok((names, json!(rows)))
}

/// The rows of `sql` on people, departments and roles, as many as it names.
fn rows(sql: &str) -> Value {
    let tables = select_of(sql).tables.len();
    let known = [emp(), dep(), job()].into_iter().take(tables).collect();
    match answer(sql, known) {
        Ok((_, rows)) => rows,
        Err(error) => panic!("{sql}: {error:?}"),
    }
}

/// What `sql` is refused with.
fn refusal(sql: &str) -> String {
    let tables = select_of(sql).tables.len();
    let known = [emp(), dep(), job()].into_iter().take(tables).collect();
    match answer(sql, known) {
        Ok(rows) => panic!("{sql}: {rows:?}"),
        Err(error) => error.details,
    }
}

#[rstest]
#[case::inner("JOIN", json!([["ann", "Alpha"], ["bob", "Beta"], ["cat", "Alpha"]]))]
#[case::left("LEFT JOIN", json!([["ann", "Alpha"], ["bob", "Beta"], ["cat", "Alpha"], ["dan", null], ["eve", null]]))]
#[case::right("RIGHT JOIN", json!([["ann", "Alpha"], ["bob", "Beta"], ["cat", "Alpha"], [null, "Gamma"], [null, "None"]]))]
#[case::full("FULL JOIN", json!([
    ["ann", "Alpha"], ["bob", "Beta"], ["cat", "Alpha"], ["dan", null], ["eve", null], [null, "Gamma"], [null, "None"]
]))]
fn a_join_keeps_the_rows_that_it_says(#[case] join: &str, #[case] expected: Value) {
    let by_key = format!("SELECT e.name, d.title FROM emp e {join} dep d ON e.dept = d.code");
    assert_eq!(rows(&by_key), expected);

    // The same on each pair, and with the sides changed over.
    let by_pair = format!("{by_key} OR false");
    assert_eq!(rows(&by_pair), expected);
    let swapped = by_key.replace("e.dept = d.code", "d.code = e.dept");
    assert_eq!(rows(&swapped), expected);
}

#[rstest]
#[case::no_condition("emp e CROSS JOIN dep d", json!(20))]
#[case::commas("emp e, dep d", json!(20))]
#[case::commas_and_where("emp e, dep d WHERE e.dept = d.code", json!(3))]
#[case::less("emp e JOIN dep d ON e.pay < d.budget", json!(5))]
#[case::computed("emp e JOIN dep d ON upper(e.dept) = d.name", json!(3))]
#[case::two_fields_of_one_table("emp e JOIN dep d ON d.name = upper(d.code)", json!(15))]
#[case::two_fields_of_the_table_before("emp e JOIN dep d ON e.name = lower(e.name)", json!(20))]
#[case::two_keys("emp e JOIN dep d ON e.dept = d.code AND e.pay = d.budget", json!(1))]
#[case::a_key_and_more("emp e JOIN dep d ON e.dept = d.code AND e.pay > d.budget", json!(1))]
#[case::three_tables("emp e JOIN dep d ON e.dept = d.code JOIN job j ON j.who = e.name", json!(3))]
#[case::a_key_of_two_tables(
    "emp e JOIN dep d ON e.dept = d.code JOIN job j ON concat(e.name, d.title) = concat(j.who, 'Alpha')", json!(3)
)]
#[case::three_with_unmatched("emp e JOIN dep d ON e.dept = d.code LEFT JOIN job j ON j.who = e.name", json!(4))]
fn rows_are_matched_by_any_condition(#[case] from: &str, #[case] expected: Value) {
    assert_eq!(
        rows(&format!("SELECT count(*) FROM {from}")),
        json!([[expected]])
    );
}

#[rstest]
#[case::on_the_kept_side("LEFT JOIN dep d ON e.dept = d.code AND e.pay > 15",
    json!([["ann", null], ["bob", "Beta"], ["cat", "Alpha"], ["dan", null], ["eve", null]]))]
#[case::on_the_other_side("LEFT JOIN dep d ON e.dept = d.code AND d.budget > 15",
    json!([["ann", null], ["bob", "Beta"], ["cat", null], ["dan", null], ["eve", null]]))]
#[case::on_the_kept_side_of_a_right_join("RIGHT JOIN dep d ON e.dept = d.code AND d.budget > 15",
    json!([["bob", "Beta"], [null, "Alpha"], [null, "Gamma"], [null, "None"]]))]
#[case::where_after_the_join("LEFT JOIN dep d ON e.dept = d.code WHERE d.title IS NULL",
    json!([["dan", null], ["eve", null]]))]
#[case::where_of_both("LEFT JOIN dep d ON e.dept = d.code WHERE d.budget > 15 AND e.pay > 1",
    json!([["bob", "Beta"]]))]
#[case::where_after_a_right_join("RIGHT JOIN dep d ON e.dept = d.code WHERE e.name IS NULL",
    json!([[null, "Gamma"], [null, "None"]]))]
#[case::where_of_an_inner_join("JOIN dep d ON e.dept = d.code WHERE e.pay < d.budget AND d.title LIKE 'B%'",
    json!([["bob", "Beta"]]))]
fn an_on_chooses_the_matches_and_a_where_the_rows(#[case] join: &str, #[case] expected: Value) {
    let sql = format!("SELECT e.name, d.title FROM emp e {join}");
    assert_eq!(rows(&sql), expected);
}

/// A later join that keeps its own rows adds some that the `WHERE` must still see.
#[test]
fn a_where_holds_after_every_join() {
    let sql = "SELECT e.name, j.role FROM emp e JOIN dep d ON e.dept = d.code \
               RIGHT JOIN job j ON j.who = e.name WHERE e.pay > 15";
    assert_eq!(rows(sql), json!([["cat", "dev"]]));
}

#[rstest]
#[case::order("ORDER BY d.title DESC, e.pay DESC", json!([["bob"], ["cat"], ["ann"]]))]
#[case::nulls_first("ORDER BY d.budget, e.name DESC", json!([["cat"], ["ann"], ["bob"]]))]
#[case::limit("LIMIT 2", json!([["ann"], ["bob"]]))]
#[case::offset("LIMIT 1 OFFSET 1", json!([["bob"]]))]
#[case::order_and_offset("ORDER BY e.name DESC LIMIT 1 OFFSET 2", json!([["ann"]]))]
#[case::where_and_limit("WHERE e.pay > 15 LIMIT 1", json!([["bob"]]))]
fn rows_come_in_the_order_asked_for(#[case] end: &str, #[case] expected: Value) {
    let sql = format!("SELECT e.name FROM emp e JOIN dep d ON e.dept = d.code {end}");
    assert_eq!(rows(&sql), expected);
}

#[rstest]
#[case::groups("d.title, count(*), sum(e.pay)", "GROUP BY d.title", json!([["Alpha", 2, 40], ["Beta", 1, 20]]))]
#[case::having("d.title", "GROUP BY d.title HAVING count(*) > 1", json!([["Alpha"]]))]
#[case::distinct("DISTINCT d.title", "", json!([["Alpha"], ["Beta"]]))]
#[case::filtered("count(*)", "WHERE e.pay + d.budget < 45", json!([[2]]))]
fn joined_rows_are_grouped(#[case] columns: &str, #[case] end: &str, #[case] expected: Value) {
    let sql = format!("SELECT {columns} FROM emp e JOIN dep d ON e.dept = d.code {end}");
    assert_eq!(rows(&sql), expected);
}

#[rstest]
#[case::by_table("e.name, d.name AS dn, upper(title)", &["e.name", "d.name AS dn", "upper(title)"])]
#[case::by_the_only_table_that_has_it("title, pay", &["d.title", "e.pay"])]
#[case::every_field_of_one("d.*, pay", &["d.code", "d.title", "d.name", "d.budget", "e.pay"])]
#[case::every_field("*", &["e.name", "e.dept", "e.pay", "d.code", "d.title", "d.name", "d.budget"])]
fn columns_are_named_by_their_tables(#[case] columns: &str, #[case] expected: &[&str]) {
    let sql = format!("SELECT {columns} FROM emp e JOIN dep d ON dept = code");
    let names = answer(&sql, vec![emp(), dep()]).map(|(names, _)| names);
    assert_eq!(
        names,
        Ok(expected.iter().map(ToString::to_string).collect())
    );
}

#[test]
fn a_table_without_an_alias_is_named_with_its_place() {
    let sql = "SELECT emp.name, dep.title FROM emp JOIN dep ON emp.dept = dep.code LIMIT 1";
    let names = answer(sql, vec![emp(), dep()]).map(|(names, _)| names);
    assert_eq!(
        names,
        Ok(vec!["emp_0.name".to_owned(), "dep_1.title".to_owned()])
    );
}

/// `a.b` is the field `b` of `a` where there is one, and the field `a.b` of another table where not.
#[test]
fn a_name_with_a_dot_is_of_the_table_that_it_names() {
    let left = || (columns(&[("x", FieldType::Long)]), json!([[1]]));
    let dotted = || {
        (
            columns(&[("a.x", FieldType::Long), ("a.y", FieldType::Long)]),
            json!([[2, 3]]),
        )
    };

    let found = |sql, tables| answer(sql, tables).map(|(_, rows)| rows);
    let expected = Ok(json!([[1, 3]]));
    assert_eq!(
        found("SELECT a.x, a.y FROM t a JOIN u b", vec![left(), dotted()]),
        expected
    );
    assert_eq!(
        found("SELECT a.x, a.y FROM u b JOIN t a", vec![dotted(), left()]),
        expected
    );
}

#[rstest]
#[case::in_two_tables(
    "SELECT name FROM emp e JOIN dep d",
    "VerificationException[Field name [name] is ambiguous]"
)]
#[case::in_none(
    "SELECT e.title FROM emp e JOIN dep d",
    "can't resolve Symbol(namespace=FIELD_NAME, name=e.title) in type env"
)]
#[case::of_no_table(
    "SELECT z.name FROM emp e JOIN dep d",
    "can't resolve Symbol(namespace=FIELD_NAME, name=z.name) in type env"
)]
#[case::in_the_on(
    "SELECT e.name FROM emp e JOIN dep d ON e.nope = d.code",
    "can't resolve Symbol(namespace=FIELD_NAME, name=e.nope) in type env"
)]
#[case::in_the_where(
    "SELECT e.name FROM emp e JOIN dep d WHERE nope = 1",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::in_the_having(
    "SELECT count(*) FROM emp e JOIN dep d HAVING max(nope) = 1",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::of_a_later_table(
    "SELECT e.name FROM emp e JOIN dep d ON j.who = e.name JOIN job j",
    "The ON of a JOIN can only name the tables up to that JOIN"
)]
fn a_name_that_is_not_one_field_is_refused(#[case] sql: &str, #[case] expected: &str) {
    assert_eq!(refusal(sql).lines().next(), Some(expected), "{sql}");
}

#[rstest]
#[case::types("e.pay = d.code")]
#[case::no_condition("e.pay")]
fn a_condition_that_is_none_is_refused(#[case] on: &str) {
    let details = refusal(&format!("SELECT e.name FROM emp e JOIN dep d ON {on}"));
    assert!(!details.is_empty());
}

/// Two columns of a `SELECT` with one name are only a mistake where the name is asked for.
#[test]
fn a_column_that_a_select_has_twice_is_ambiguous() {
    let twice = || {
        (
            columns(&[
                ("a", FieldType::Long),
                ("a", FieldType::Long),
                ("b", FieldType::Long),
            ]),
            json!([[1, 2, 3]]),
        )
    };
    let of = |sql| answer(sql, vec![twice()]);

    let sql = "SELECT b FROM (SELECT a, a, b FROM ex LIMIT 1) AS t";
    assert_eq!(of(sql), Ok((vec!["b".to_owned()], json!([[3]]))));
    let refused = of(&sql.replacen('b', "a", 1)).map_err(|error| error.kind);
    assert_eq!(refused, Err("VerificationException".to_owned()));
}

#[test]
fn a_field_keeps_all_its_digits() {
    let most = || {
        (
            columns(&[("a", FieldType::UnsignedLong)]),
            json!([[u64::MAX]]),
        )
    };
    let found = answer("SELECT x.a FROM t x, t y", vec![most(), most()]);
    assert_eq!(found.map(|(_, rows)| rows), Ok(json!([[u64::MAX]])));
}

#[test]
fn an_answer_has_the_most_rows_at_most() {
    let many = |name| {
        (
            columns(&[(name, FieldType::Long)]),
            (0..20).map(|n| json!([n])).collect(),
        )
    };

    let found = answer(
        "SELECT x, y FROM t a, u b LIMIT 1000",
        vec![many("x"), many("y")],
    );
    let count = found.map(|(_, rows)| rows.as_array().map(Vec::len));
    assert_eq!(count, Ok(usize::try_from(MOST).ok()));
}
