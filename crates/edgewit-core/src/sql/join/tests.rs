use rstest::rstest;
use serde_json::{Value, json};

use super::{Join, Rows, Schema};
use crate::{
    mapping::{FieldType, Mappings},
    sql::{
        SqlError,
        expression::{Context, Dialect},
        parser::select_of,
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

/// The names and the rows of the answer to `sql` on `tables`.
fn answer(sql: &str, tables: Vec<(Schema, Value)>) -> Result<(Vec<String>, Value), SqlError> {
    let (schemas, rows): (Vec<_>, Vec<_>) = tables.into_iter().unzip();
    let join = Join::new(&select_of(sql), schemas, (Context::new(Dialect::Sql), MOST))?;
    let mut matched = Rows::default();
    for next in rows {
        matched = join.matched(matched, rows_of(&next))?;
    }
    let (columns, rows) = join.answer(matched)?;
    let names = columns.into_iter().map(|column| column.name).collect();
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
#[case::by_table("e.name, d.name AS dn, upper(title)", &["e.name", "d.name", "upper(title)"])]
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

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "byte"}, "f": {"type": "double"}, "t": {"type": "text"},
        "short": {"type": "keyword", "ignore_above": 2}, "off": {"type": "keyword", "index": false},
    }}))
    .unwrap_or_default()
}

/// The query for the documents of the index `i` that joins `t`, whose rows are `left`.
fn asked(join: &str, left: &Value) -> Value {
    asked_of(vec![mappings()], join, left)
}

/// As [`asked`], of several `indices` as one.
fn asked_of(indices: Vec<Mappings>, join: &str, left: &Value) -> Value {
    let table = columns(&[
        ("a", FieldType::Keyword),
        ("m", FieldType::Long),
        ("d", FieldType::Double),
    ]);
    let select = select_of(&format!("SELECT i.k FROM t {join}"));
    let context = Context::new(Dialect::Sql);
    let schemas = vec![
        table,
        Schema::Index(Box::new(mappings()), indices),
        columns(&[("z", FieldType::Long)]),
    ];
    let schemas = schemas.into_iter().take(select.tables.len()).collect();
    let join = match Join::new(&select, schemas, (context, MOST)) {
        Ok(join) => join,
        Err(error) => panic!("{error:?}"),
    };
    let fetch = join
        .matched(Rows::default(), rows_of(left))
        .and_then(|rows| join.fetch(1, &rows));
    match fetch {
        Ok(Some(fetch)) => fetch.body["query"].clone(),
        other => panic!("{other:?}"),
    }
}

/// Every document, where the index is asked for no value.
fn every() -> Value {
    json!({"match_all": {}})
}

#[rstest]
#[case::text("JOIN i ON i.k = t.a", json!({"terms": {"k": ["x", "y"]}}))]
#[case::swapped("JOIN i ON t.a = i.k", json!({"terms": {"k": ["x", "y"]}}))]
#[case::numbers_that_fit("JOIN i ON i.n = t.m", json!({"terms": {"n": [1, 2]}}))]
#[case::left("LEFT JOIN i ON i.k = t.a", json!({"terms": {"k": ["x", "y"]}}))]
#[case::right("RIGHT JOIN i ON i.k = t.a", every())]
#[case::full("FULL JOIN i ON i.k = t.a", every())]
#[case::computed("JOIN i ON upper(i.k) = t.a", every())]
#[case::a_fraction("JOIN i ON i.f = t.d", every())]
#[case::a_fraction_and_whole_numbers("JOIN i ON i.n = t.d", every())]
#[case::analyzed("JOIN i ON i.t = t.a", every())]
#[case::not_indexed("JOIN i ON i.off = t.a", every())]
#[case::no_equality("JOIN i ON i.n < t.m", every())]
fn an_index_is_asked_for_the_values_of_the_tables_before_it(
    #[case] join: &str,
    #[case] expected: Value,
) {
    let left = json!([
        ["y", 2, 1.5],
        ["x", 1, 1.0],
        ["x", 3_000_000_000_i64, 2.0],
        [null, null, null]
    ]);
    assert_eq!(asked(join, &left), expected);
}

/// Documents with a value that the field ignores are not found by it.
#[test]
fn an_index_is_not_asked_for_values_that_it_ignores() {
    let of = |value: &str| {
        asked(
            "JOIN i ON i.short = t.a",
            &json!([["b", 1, 1], [value, 1, 1]]),
        )
    };
    assert_eq!(of("aa"), json!({"terms": {"short": ["aa", "b"]}}));
    assert_eq!(of("aaa"), every());
}

/// Each index of a table has mappings of its own, and one alone may not find a value.
#[rstest]
#[case::another_type(json!({"k": {"type": "text"}, "n": {"type": "long"}}), "k", every())]
#[case::no_such_field(json!({"n": {"type": "long"}}), "k", every())]
#[case::the_same_type(json!({"k": {"type": "keyword"}}), "k", json!({"terms": {"k": ["x"]}}))]
#[case::another_whole_number(json!({"n": {"type": "integer"}}), "n", json!({"terms": {"n": [1]}}))]
fn every_index_of_a_table_must_find_the_values(
    #[case] other: Value,
    #[case] field: &str,
    #[case] expected: Value,
) {
    let other = Mappings::parse(&json!({"properties": other})).unwrap_or_default();
    let of = if field == "k" { "a" } else { "m" };
    let join = format!("JOIN i ON i.{field} = t.{of}");
    let left = json!([["x", 1, 1.0]]);
    assert_eq!(asked_of(vec![mappings(), other], &join, &left), expected);
}

/// A `long` can be what an `integer` of the other index cannot, and a search of both for it is a mistake.
#[test]
fn a_number_that_one_index_cannot_have_is_not_asked_for() {
    let other = json!({"properties": {"n": {"type": "long"}}});
    let other = Mappings::parse(&other).unwrap_or_default();
    let left = json!([["x", 3_000_000_000_i64, 1.0]]);
    let found = asked_of(vec![mappings(), other], "JOIN i ON i.n = t.m", &left);
    assert_eq!(found, every());
}

#[test]
fn an_index_is_asked_for_ten_thousand_values_at_most() {
    let of = |count: i32| {
        let left = (0..count).map(|n| json!([n.to_string(), n, n])).collect();
        asked("JOIN i ON i.k = t.a", &left)
    };
    let terms = of(10_000)["terms"]["k"].as_array().map(Vec::len);
    assert_eq!(terms, Some(10_000));
    assert_eq!(of(10_001), every());
}

#[rstest]
#[case::in_the_on("JOIN i ON i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_where("JOIN i WHERE i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_on_of_a_left_join("LEFT JOIN i ON i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_where_of_a_left_join("LEFT JOIN i WHERE i.n > 5", every())]
#[case::in_the_on_of_a_right_join("RIGHT JOIN i ON i.n > 5", every())]
#[case::in_the_where_of_a_right_join("RIGHT JOIN i WHERE i.n > 5", every())]
#[case::of_both_tables("JOIN i ON i.n > t.m", every())]
#[case::before_a_right_join("JOIN i RIGHT JOIN u ON true WHERE i.n > 5", every())]
fn an_index_is_asked_what_only_it_must_meet(#[case] join: &str, #[case] expected: Value) {
    let left = json!([["x", 1, 1.0]]);
    assert_eq!(asked(join, &left), expected);
}

#[test]
fn an_index_is_asked_for_everything_at_once() {
    let join = "JOIN i ON i.k = t.a AND i.n > 5 AND i.n < 9";
    let clauses = asked(join, &json!([["x", 1, 1.0]])).to_string();
    for part in ["{\"terms\":{\"k\":[\"x\"]}}", "{\"gt\":5}", "{\"lt\":9}"] {
        assert!(clauses.contains(part), "{clauses}");
    }
}

/// The named fields of the documents that meet what the index could not tell.
#[test]
fn the_rows_of_an_index_have_the_fields_that_are_named() {
    let select = select_of("SELECT i.n FROM i JOIN t ON i.k = t.a WHERE upper(i.k) = 'X'");
    let schemas = vec![
        Schema::Index(Box::new(mappings()), vec![mappings()]),
        columns(&[("a", FieldType::Keyword)]),
    ];
    let context = || Context::new(Dialect::Sql);
    let sources = [
        json!({"k": "x", "n": 1, "f": 1.5}),
        json!({"k": "y", "n": 2}),
        json!({"k": "X"}),
    ];

    let rows = Join::new(&select, schemas, (context(), MOST)).and_then(|join| {
        let fetch = join.fetch(0, &Rows::default())?;
        fetch.map_or(Ok(vec![]), |fetch| fetch.rows(&sources, &context()))
    });

    assert_eq!(
        rows.map(|rows| json!(rows)),
        Ok(json!([["x", 1], ["X", null]]))
    );
}
