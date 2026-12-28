use jiff::civil::date;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Arith, Context, Dialect, Expr, bind, parse};
use crate::{
    mapping::{FieldType, TextField},
    ppl,
    sql::{SqlError, kind::Kind, lexer::tokens, rows::cell},
};

pub mod answers;

pub(super) fn read(text: &str, dialect: Dialect) -> Result<Expr, usize> {
    let tokens = tokens(text).unwrap_or_default();
    let mut at = 0;
    let expr = parse(&tokens, &mut at, dialect, |word| {
        word.eq_ignore_ascii_case("from")
    })?;
    if at == tokens.len() {
        Ok(expr)
    } else {
        Err(at)
    }
}

/// The rows that expressions are computed on: OpenSearch gave its answers on the same.
pub(super) fn rows() -> [Value; 5] {
    [
        json!({"k": "a", "n": 1, "f": 1.5, "ts": "2024-01-31T10:15:30Z", "b": true, "t": "hello a"}),
        json!({"k": "b", "n": 2, "f": 2.5, "ts": "2024-02-29T23:59:59.123Z", "b": false, "t": "hello b"}),
        json!({"k": "a", "n": 3, "ts": "2023-12-31T00:00:00Z", "b": true, "t": "hello a"}),
        json!({"k": "c", "n": -4, "f": 0.5, "t": "hello c"}),
        json!({"k": "Ab", "n": 5, "f": 9.0, "ts": "1999-07-04T12:00:00Z", "b": false, "t": "hello Ab"}),
    ]
}

/// A row of numbers of each type.
fn numbers() -> Value {
    json!({"k": "x,y", "l": -3, "n": 1, "f": 2.5, "e": 2.5, "b": true})
}

pub(super) fn field_kind(name: &str) -> Result<Kind, SqlError> {
    Ok(Kind::from(match name {
        "k" => FieldType::Keyword,
        "t" => FieldType::Text(TextField::default()),
        "n" => FieldType::Integer,
        "l" | "z" => FieldType::Long,
        "e" => FieldType::Float,
        "f" => FieldType::Double,
        "b" => FieldType::Boolean,
        "ts" => FieldType::Date(None),
        other => return Err(SqlError::unknown_field(other)),
    }))
}

/// The type of `text` and its value on each of `rows`.
fn run(text: &str, dialect: Dialect, rows: &[Value]) -> Result<(Kind, Vec<Value>), SqlError> {
    let expr = read(text, dialect).unwrap_or_else(|at| panic!("{text} at {at}"));
    let bound = bind(&expr, dialect, &field_kind)?;
    let context = Context {
        dialect,
        now: date(2026, 12, 24).at(12, 23, 29, 0),
    };
    let values = rows
        .iter()
        .map(|row| {
            let field = |name: &str| match (field_kind(name), row.get(name)) {
                (Ok(kind), Some(value)) => cell(&kind, value),
                _ => Value::Null,
            };
            bound.evaluate(&context, &field)
        })
        .collect::<Result<_, SqlError>>()?;
    Ok((bound.kind, values))
}

/// The type of `text` in the words of `dialect`, and its values: one when all rows have the same.
pub fn answer(text: &str, dialect: Dialect) -> (String, String) {
    match run(text, dialect, &rows()) {
        Ok((kind, values)) => {
            let mut values: Vec<String> = values.iter().map(Value::to_string).collect();
            values.dedup();
            let name = match dialect {
                Dialect::Sql => kind.name(),
                Dialect::Ppl => ppl::type_name(&kind),
            };
            (name.to_owned(), values.join(" "))
        }
        Err(error) => (error.kind, error.details),
    }
}

/// An expression, its type in SQL, its type in PPL and its values. A type is empty where the language does not take
/// the expression, or gives other values.
pub type Answer = (&'static str, &'static str, &'static str, &'static str);

pub fn assert_answers(expected: &[Answer]) {
    let mut wrong = Vec::new();
    for (text, sql, ppl, values) in expected {
        for (dialect, kind) in [(Dialect::Sql, sql), (Dialect::Ppl, ppl)] {
            if kind.is_empty() {
                continue;
            }
            let found = answer(text, dialect);
            if found != ((*kind).to_owned(), (*values).to_owned()) {
                wrong.push(format!(
                    "{dialect:?}: {text} is {found:?}, not {kind} {values}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn arithmetic_binds_tighter_than_comparison() {
    let read = read("n + 2 * i - 1 > 0", Dialect::Sql);

    let field = |name: &str| Box::new(Expr::Field(name.to_owned()));
    let number = |value: i64| Box::new(Expr::Literal(value.into()));
    assert_eq!(
        read,
        Ok(Expr::Compare(
            crate::sql::parser::Op::Gt,
            Box::new(Expr::Arith(
                Arith::Sub,
                Box::new(Expr::Arith(
                    Arith::Add,
                    field("n"),
                    Box::new(Expr::Arith(Arith::Mul, number(2), field("i"))),
                )),
                number(1),
            )),
            number(0),
        ))
    );
}

#[rstest]
#[case::sql_reads_any_function("nope(k)", Dialect::Sql, Ok(()))]
#[case::ppl_refuses_an_unknown_function_at_its_parenthesis("nope(k)", Dialect::Ppl, Err(1))]
#[case::an_open_parenthesis("(n + 1", Dialect::Sql, Err(4))]
#[case::a_missing_operand("n +", Dialect::Sql, Err(2))]
#[case::a_keyword("from", Dialect::Sql, Err(0))]
fn parse_errors_name_the_token(
    #[case] text: &str,
    #[case] dialect: Dialect,
    #[case] expected: Result<(), usize>,
) {
    assert_eq!(read(text, dialect).map(|_| ()), expected);
}

#[rstest]
#[case("upper(k)", "keyword", json!("X,Y"))]
#[case("length(k)", "integer", json!(3))]
#[case("concat(k, \"z\")", "keyword", json!("x,yz"))]
#[case("substring(k, 2)", "keyword", json!(",y"))]
#[case("substring(k, 1, 1)", "keyword", json!("x"))]
#[case("l / 2", "long", json!(-1))]
#[case("l % 2", "long", json!(-1))]
#[case("mod(l, 2)", "long", json!(1))]
#[case("n + 1", "integer", json!(2))]
#[case("l * f", "double", json!(-7.5))]
#[case("e * 2", "float", json!(5.0))]
#[case("l / 0", "long", Value::Null)]
#[case("ceil(f)", "long", json!(3))]
#[case("round(f)", "double", json!(3.0))]
#[case("round(l)", "long", json!(-3))]
#[case("round(f, 1)", "double", json!(2.5))]
#[case("abs(l)", "long", json!(3))]
#[case("sqrt(l)", "double", Value::Null)]
#[case("pow(n, 2)", "double", json!(1.0))]
#[case("ifnull(z, 0)", "long", json!(0))]
#[case("1 + 2", "integer", json!(3))]
#[case("1.5", "double", json!(1.5))]
#[case("l - -1", "long", json!(-2))]
#[case("l -1", "long", json!(-4))]
fn sql_values_and_types(#[case] text: &str, #[case] kind: &str, #[case] value: Value) {
    let found = run(text, Dialect::Sql, &[numbers()]).map(|(found, values)| (found.name(), values));

    assert_eq!(found, Ok((kind, vec![value])));
}

#[rstest]
#[case("n + 1", "bigint", json!(2))]
#[case("n / 2", "int", json!(0))]
#[case("mod(l, 2)", "bigint", json!(-1))]
#[case("ceil(f)", "double", json!(3.0))]
#[case("round(e)", "float", json!(3.0))]
#[case("if(l > 0, \"pos\", \"neg\")", "string", json!("neg"))]
#[case("if(isnull(z), 1, 0)", "int", json!(1))]
#[case("k + 1", "double", Value::Null)]
#[case("abs(k)", "double", Value::Null)]
#[case("if(isnull(z), 0, l)", "bigint", json!(0))]
fn ppl_values_and_types(#[case] text: &str, #[case] kind: &str, #[case] value: Value) {
    let found = run(text, Dialect::Ppl, &[numbers()])
        .map(|(found, values)| (ppl::type_name(&found), values));

    assert_eq!(found, Ok((kind, vec![value])));
}

#[rstest]
#[case::a_string_function(
    "length(l)",
    Dialect::Sql,
    "length function expected {[STRING]}, but got [LONG]"
)]
#[case::too_many_arguments(
    "upper(k, k)",
    Dialect::Sql,
    "upper function expected {[STRING]}, but got [STRING,STRING]"
)]
#[case::a_number_function(
    "abs(k)",
    Dialect::Sql,
    "abs function expected {[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE]}, but got [STRING]"
)]
#[case::arithmetic_on_text(
    "k + 1",
    Dialect::Sql,
    "+ function expected {[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}, but got [STRING,INTEGER]"
)]
#[case::concat_of_a_number(
    "concat(k, l)",
    Dialect::Sql,
    "invalid to get stringValue from value of type LONG"
)]
#[case::an_unknown_function(
    "nope(k)",
    Dialect::Sql,
    "The following method is not supported in Schema: nope"
)]
#[case::ppl_names_the_function_in_capitals(
    "upper(l)",
    Dialect::Ppl,
    "UPPER function expects {[STRING]}, but got [LONG]"
)]
#[case::an_unknown_field(
    "upper(zz)",
    Dialect::Sql,
    "can't resolve Symbol(namespace=FIELD_NAME, name=zz) in type env"
)]
fn wrong_arguments_are_refused(
    #[case] text: &str,
    #[case] dialect: Dialect,
    #[case] details: &str,
) {
    let found = run(text, dialect, &[numbers()]).map_err(|error| error.details);

    assert_eq!(found, Err(details.to_owned()));
}

#[test]
fn fields_lists_every_field_read() {
    let expr =
        read("if(b, concat(k, upper(t)), \"z\")", Dialect::Sql).unwrap_or_else(|at| panic!("{at}"));
    let mut names = Vec::new();

    expr.fields(&mut names);

    assert_eq!(names, ["b", "k", "t"]);
}

#[rstest]
#[case::abs_of_nothing(
    "abs()",
    "ABS function expects {[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE]}, but got []"
)]
#[case::mod_of_one(
    "mod(l)",
    "MOD function expects {[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}, but got [LONG]"
)]
#[case::round_of_three(
    "round(f, 1, 2)",
    "ROUND function expects {[INTEGER],[LONG],[FLOAT],[DOUBLE],[INTEGER,INTEGER],[LONG,INTEGER],[FLOAT,INTEGER],[DOUBLE,INTEGER]}, but got [DOUBLE,INTEGER,INTEGER]"
)]
fn ppl_refuses_a_wrong_number_of_arguments(#[case] text: &str, #[case] details: &str) {
    let found = run(text, Dialect::Ppl, &[numbers()]).map_err(|error| error.details);

    assert_eq!(found, Err(details.to_owned()));
}
