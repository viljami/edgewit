use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Column, Columns, Expression, Item, Op, Order, Select, Statement, compared, parse, select_of,
};
use crate::sql::{
    SqlError,
    expression::{Aggregate, Expr, Function, Join},
};

fn field(name: &str) -> String {
    name.to_owned()
}

fn read(name: &str) -> Expr {
    Expr::Field(field(name))
}

fn value(value: Value) -> Expr {
    Expr::Literal(value)
}

fn not(expr: Expr) -> Expr {
    Expr::Not(Box::new(expr))
}

fn select(sql: &str) -> Result<Select, SqlError> {
    parse(sql).map(|statement| match statement {
        Statement::Select(select) => *select,
        other => panic!("not a SELECT: {other:?}"),
    })
}

fn column(name: &str, alias: Option<&str>) -> Column {
    Column {
        item: Item::Field(field(name)),
        alias: alias.map(field),
    }
}

#[test]
fn a_full_select_is_read() {
    let select = select(
        "select k AS key, `o.x` from logs-* where n >= 1 and not (k in ('a', \"b\") or t like 'a%') \
         order by n desc nulls first, k limit 5 offset 2;",
    );

    assert_eq!(
        select,
        Ok(Select {
            distinct: false,
            columns: Columns::Named(vec![column("k", Some("key")), column("o.x", None),]),
            index: field("logs-*"),
            tables: vec![],
            filter: Some(Expr::Join(
                Join::And,
                Box::new(compared("n", Op::Ge, json!(1))),
                Box::new(not(Expr::Join(
                    Join::Or,
                    Box::new(Expr::In(
                        Box::new(read("k")),
                        vec![Expr::Literal(json!("a")), Expr::Literal(json!("b"))]
                    )),
                    Box::new(Expr::Like(
                        Box::new(read("t")),
                        Box::new(value(json!("a%")))
                    )),
                ))),
            )),
            group: vec![],
            having: None,
            order: vec![
                Order {
                    field: field("n"),
                    expr: Expr::Field(field("n")),
                    ascending: false,
                    nulls_first: true
                },
                Order {
                    field: field("k"),
                    expr: Expr::Field(field("k")),
                    ascending: true,
                    nulls_first: true
                },
            ],
            limit: Some(5),
            offset: 2,
        })
    );
}

#[rstest]
#[case::star("SELECT * FROM a", Columns::All)]
#[case::bare_alias("SELECT k key FROM a", Columns::Named(vec![column("k", Some("key"))]))]
fn columns_are_read(#[case] sql: &str, #[case] columns: Columns) {
    assert_eq!(select(sql).map(|select| select.columns), Ok(columns));
}

#[rstest]
#[case::is_not_null("x IS NOT NULL", not(Expr::IsNull(Box::new(read("x")))))]
#[case::not_between("x NOT BETWEEN 1 AND 2.5", not(Expr::Between(Box::new(read("x")), Box::new(value(json!(1))), Box::new(value(json!(2.5))))))]
#[case::not_equal("x <> true", compared("x", Op::Ne, json!(true)))]
#[case::a_function("abs(x) < y", Expr::Compare(Op::Lt, Box::new(Expr::Call(field("abs"), vec![read("x")])), Box::new(read("y"))))]
fn conditions_are_read(#[case] condition: &str, #[case] expected: Expr) {
    let read = select(&format!("SELECT * FROM a WHERE {condition}"));

    assert_eq!(read.map(|select| select.filter), Ok(Some(expected)));
}

#[test]
fn mysql_limit_takes_the_offset_first() {
    let read = select("SELECT * FROM a LIMIT 3, 4");

    assert_eq!(
        read.map(|select| (select.offset, select.limit)),
        Ok((3, Some(4)))
    );
}

#[rstest]
#[case::missing_columns("SELECT FROM sq", SqlError::parser("FROM", 11))]
#[case::early_end("SELECT k FROM sq WHERE", SqlError::eof())]
#[case::a_group_by_an_aggregate("SELECT count(*) FROM sq GROUP BY 1", SqlError::parser("1", 34))]
#[case::a_place_past_the_columns(
    "SELECT k FROM sq GROUP BY 2",
    SqlError::semantic("Ordinal [2] is out of bound of select item list")
)]
#[case::a_percentile_without_a_percent("SELECT percentile(n) FROM sq", SqlError::parser(")", 20))]
#[case::not_a_query("SELEC", SqlError::not_a_query("SELEC"))]
#[case::trailing("SELECT k FROM sq sq sq", SqlError::parser("sq", 22))]
#[case::show(
    "SHOW TABLES",
    SqlError::illegal_argument("Expected syntax example: 'SHOW TABLES LIKE <table pattern>'")
)]
#[case::describe(
    "DESCRIBE sq",
    SqlError::illegal_argument(
        "Expected syntax example: 'DESCRIBE TABLES LIKE <table pattern> [COLUMNS LIKE <column pattern>]'"
    )
)]
fn bad_statements_are_refused_as_opensearch_refuses_them(
    #[case] sql: &str,
    #[case] error: SqlError,
) {
    assert_eq!(parse(sql), Err(error));
}

#[test]
fn a_grouped_select_is_read() {
    let read_select = select(
        "SELECT k, count(*) AS c, avg(n), COUNT(DISTINCT t) FROM sq GROUP BY k HAVING c > 1 ORDER BY count(*) DESC",
    );

    let aggregate = |function, argument: Option<&str>, distinct| Aggregate {
        function,
        argument: argument.map(read),
        distinct,
        filter: None,
        time: None,
    };
    let shown = |aggregate: Aggregate, name: &str, alias: Option<&str>| Column {
        item: Item::Expression(Expression {
            expr: aggregate.into(),
            name: field(name),
        }),
        alias: alias.map(field),
    };
    let count = || aggregate(Function::Count, None, false);
    assert_eq!(
        read_select,
        Ok(Select {
            columns: Columns::Named(vec![
                column("k", None),
                shown(count(), "count(*)", Some("c")),
                shown(aggregate(Function::Avg, Some("n"), false), "avg(n)", None),
                shown(
                    aggregate(Function::Count, Some("t"), true),
                    "COUNT(DISTINCT t)",
                    None
                ),
            ]),
            index: field("sq"),
            tables: vec![],
            group: vec![read("k")],
            having: Some(Expr::Compare(
                Op::Gt,
                Box::new(count().into()),
                Box::new(value(json!(1)))
            )),
            order: vec![Order {
                field: field("count(*)"),
                expr: count().into(),
                ascending: false,
                nulls_first: false
            }],
            ..Select::default()
        })
    );
}

#[rstest]
#[case::of_an_expression("max( n + 1 )", Function::Max, Some("n + 1"), None)]
#[case::of_some_rows("count(*) FILTER(WHERE n > 1)", Function::Count, None, Some("n > 1"))]
#[case::another_name("STDDEV(n)", Function::StddevPop, Some("n"), None)]
fn aggregates_are_read(
    #[case] text: &str,
    #[case] function: Function,
    #[case] argument: Option<&str>,
    #[case] filter: Option<&str>,
) {
    let expr = |text: &str| {
        let select = select(&format!("SELECT * FROM a WHERE {text}"));
        select
            .unwrap_or_default()
            .filter
            .unwrap_or_else(|| panic!("{text}"))
    };
    let found = select(&format!("SELECT {text} FROM a"));

    let column = Column {
        item: Item::Expression(Expression {
            expr: Aggregate {
                function,
                argument: argument.map(expr),
                distinct: false,
                filter: filter.map(expr),
                time: None,
            }
            .into(),
            name: field(text),
        }),
        alias: None,
    };
    assert_eq!(
        found.map(|select| select.columns),
        Ok(Columns::Named(vec![column]))
    );
}

#[test]
fn a_having_without_groups_is_a_part_of_the_condition() {
    let found = select("SELECT k AS z FROM a WHERE n > 1 HAVING z = 'a'");

    assert_eq!(
        found,
        select("SELECT k AS z FROM a WHERE n > 1 AND k = 'a'")
    );
}

#[rstest]
#[case::rows("SELECT k FROM a", false)]
#[case::distinct("SELECT DISTINCT k FROM a", true)]
#[case::a_group("SELECT k FROM a GROUP BY k", true)]
#[case::in_a_column("SELECT max(n) + 1 FROM a", true)]
#[case::in_the_having("SELECT 1 FROM a HAVING count(*) > 1", true)]
#[case::in_the_order("SELECT 1 FROM a ORDER BY count(*)", true)]
fn a_statement_is_grouped(#[case] sql: &str, #[case] expected: bool) {
    assert_eq!(select(sql).map(|select| select.is_grouped()), Ok(expected));
}

#[rstest]
#[case::show("SHOW TABLES LIKE lo%_", Statement::ShowTables(field("lo%_")), "lo*?")]
#[case::describe(
    "DESCRIBE TABLES LIKE sq COLUMNS LIKE o%",
    Statement::Describe { tables: field("sq"), columns: Some(field("o%")) },
    "sq"
)]
fn catalog_statements_are_read(
    #[case] sql: &str,
    #[case] statement: Statement,
    #[case] index: &str,
) {
    let read = parse(sql);

    assert_eq!(
        read.as_ref().map(Statement::indices),
        Ok(vec![field(index)])
    );
    assert_eq!(read, Ok(statement));
}

/// What a role must allow: the indices of every part of a statement.
#[rstest]
#[case::one("SELECT a FROM ex e", &["ex"])]
#[case::none("SELECT 1", &[])]
#[case::a_join("SELECT * FROM a x JOIN b ON x.i = b.i, c", &["a", "b", "c"])]
#[case::a_select("SELECT * FROM (SELECT i FROM a) t", &["a"])]
#[case::groups_in_a_join("SELECT * FROM a JOIN (SELECT i FROM (SELECT i FROM b LIMIT 1) t GROUP BY i) u", &["a", "b"])]
#[case::in_a_column("SELECT (SELECT max(i) FROM a) AS m, 1", &["a"])]
#[case::in_a_condition("SELECT i FROM a WHERE NOT (i > 1 AND i IN (SELECT i FROM b))", &["a", "b"])]
#[case::whether_rows_exist("SELECT i FROM a WHERE EXISTS (SELECT * FROM b JOIN c)", &["a", "b", "c"])]
#[case::in_an_in("SELECT i FROM a WHERE (SELECT i FROM b) IN (SELECT i FROM c)", &["a", "c", "b"])]
#[case::in_the_on("SELECT * FROM a JOIN b ON a.i = (SELECT max(i) FROM c)", &["a", "b", "c"])]
#[case::in_the_having("SELECT count(*) FROM a HAVING count(*) > (SELECT count(*) FROM b)", &["a", "b"])]
#[case::in_the_groups("SELECT count(*) FROM a GROUP BY i + (SELECT max(i) FROM b)", &["a", "b"])]
#[case::in_the_order("SELECT i FROM a ORDER BY i - (SELECT max(i) FROM b)", &["a", "b"])]
#[case::in_a_subquery("SELECT i FROM a WHERE i IN (SELECT i FROM b WHERE i IN (SELECT i FROM c))", &["a", "b", "c"])]
#[case::in_the_from("SELECT i FROM (SELECT i FROM a WHERE i IN (SELECT i FROM b)) AS t", &["a", "b"])]
fn a_statement_names_every_index(#[case] sql: &str, #[case] expected: &[&str]) {
    let indices = parse(sql).map(|statement| statement.indices());

    assert_eq!(
        indices,
        Ok(expected.iter().map(|name| field(name)).collect())
    );
}

/// Every place that may hold a subquery takes its answer.
#[test]
fn an_answer_goes_in_the_place_of_its_subquery() {
    let of = |part: &str| {
        select(&format!(
            "SELECT i + {part} AS x FROM a JOIN b ON a.i = {part} WHERE a.i < {part} GROUP BY i + {part} \
             HAVING max(i) > {part} ORDER BY i - {part}"
        ))
    };
    let answered = of("(SELECT 7)").map(|select| {
        select.replaced(&|part| matches!(part, Expr::Select(_)).then(|| value(json!(7))))
    });

    let named = |found: Result<Select, SqlError>| {
        found.map(|mut select| {
            // As written, the subquery too.
            if let Columns::Named(columns) = &mut select.columns {
                for column in columns {
                    if let Item::Expression(expression) = &mut column.item {
                        expression.name = String::new();
                    }
                }
            }
            for order in &mut select.order {
                order.field = String::new();
            }
            select
        })
    };
    assert_eq!(named(answered), named(of("7")));
}

#[rstest]
#[case::a_field_of_a_table("SELECT 1 FROM a e JOIN b d ON true", "d.k", "k")]
#[case::another_name("SELECT 1 FROM a e JOIN b d ON true", "dk", "dk")]
#[case::a_field_in_an_object("SELECT 1 FROM a e JOIN b d ON true", "o.k", "o.k")]
#[case::the_only_table("SELECT e.k FROM (SELECT o AS e FROM a LIMIT 1) e", "e.k", "e.k")]
fn a_column_of_a_join_is_named_without_its_table(
    #[case] sql: &str,
    #[case] name: &str,
    #[case] expected: &str,
) {
    assert_eq!(select_of(sql).outer_name(name), expected);
}

#[test]
fn an_index_can_be_read_as_a_table() {
    let table = select_of("SELECT a FROM ex WHERE b > 1").as_table();
    assert_eq!((table.index.as_str(), table.tables.len()), ("", 1));
    assert!(table.filter.is_some());

    let mut indices = Vec::new();
    table.indices(&mut indices);
    assert_eq!(indices, ["ex"]);
}
