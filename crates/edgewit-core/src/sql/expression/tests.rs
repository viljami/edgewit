use rstest::rstest;
use serde_json::{Value, json};

use super::{Arith, Dialect, Expr, evaluate, kind, parse};
use crate::{
    mapping::FieldType,
    sql::{SqlError, lexer::tokens, rows::type_name},
};

fn read(text: &str, dialect: Dialect) -> Result<Expr, usize> {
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

fn field_kind(name: &str) -> Result<FieldType, SqlError> {
    Ok(match name {
        "k" | "t" => FieldType::Keyword,
        "n" | "z" => FieldType::Long,
        "i" => FieldType::Integer,
        "d" => FieldType::Double,
        "f" => FieldType::Float,
        "b" => FieldType::Boolean,
        other => return Err(SqlError::unknown_field(other)),
    })
}

/// The type and value of `text` on a row with `k` "x,y", `n` -3, `i` 1, `d` 2.5, `f` 2.5 and `b` true.
fn run(text: &str, dialect: Dialect) -> Result<(FieldType, Value), SqlError> {
    let expr = read(text, dialect).unwrap_or_else(|at| panic!("{text} at {at}"));
    let kind = kind(&expr, dialect, &field_kind)?;
    let row = json!({"k": "x,y", "n": -3, "i": 1, "d": 2.5, "f": 2.5, "b": true});
    let value = evaluate(&expr, &kind, dialect, &|name| {
        row.get(name).cloned().unwrap_or(Value::Null)
    });
    Ok((kind, value))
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
#[case("n / 2", "long", json!(-1))]
#[case("n % 2", "long", json!(-1))]
#[case("mod(n, 2)", "long", json!(1))]
#[case("i + 1", "integer", json!(2))]
#[case("n * d", "double", json!(-7.5))]
#[case("f * 2", "float", json!(5.0))]
#[case("n / 0", "long", Value::Null)]
#[case("ceil(d)", "long", json!(3))]
#[case("round(d)", "double", json!(3.0))]
#[case("round(n)", "long", json!(-3))]
#[case("round(d, 1)", "double", json!(2.5))]
#[case("abs(n)", "long", json!(3))]
#[case("sqrt(n)", "double", Value::Null)]
#[case("pow(i, 2)", "double", json!(1.0))]
#[case("ifnull(z, 0)", "long", json!(0))]
#[case("1 + 2", "integer", json!(3))]
#[case("1.5", "double", json!(1.5))]
#[case("n - -1", "long", json!(-2))]
#[case("n -1", "long", json!(-4))]
fn sql_values_and_types(#[case] text: &str, #[case] kind: &str, #[case] value: Value) {
    let found = run(text, Dialect::Sql).map(|(found, value)| (type_name(&found), value));

    assert_eq!(found, Ok((kind, value)));
}

#[rstest]
#[case("i + 1", "bigint", json!(2))]
#[case("i / 2", "int", json!(0))]
#[case("mod(n, 2)", "bigint", json!(-1))]
#[case("ceil(d)", "double", json!(3.0))]
#[case("round(f)", "float", json!(3.0))]
#[case("if(n > 0, \"pos\", \"neg\")", "string", json!("neg"))]
#[case("if(isnull(z), 1, 0)", "int", json!(1))]
#[case("k + 1", "double", Value::Null)]
#[case("abs(k)", "double", Value::Null)]
#[case("if(isnull(z), 0, n)", "bigint", json!(0))]
fn ppl_values_and_types(#[case] text: &str, #[case] kind: &str, #[case] value: Value) {
    let found =
        run(text, Dialect::Ppl).map(|(found, value)| (crate::ppl::type_name(&found), value));

    assert_eq!(found, Ok((kind, value)));
}

#[rstest]
#[case::a_string_function(
    "length(n)",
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
    "concat(k, n)",
    Dialect::Sql,
    "invalid to get stringValue from value of type LONG"
)]
#[case::an_unknown_function(
    "nope(k)",
    Dialect::Sql,
    "The following method is not supported in Schema: nope"
)]
#[case::ppl_names_the_function_in_capitals(
    "upper(n)",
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
    let found = run(text, dialect).map_err(|error| error.details);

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
    "mod(n)",
    "MOD function expects {[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}, but got [LONG]"
)]
#[case::round_of_three(
    "round(d, 1, 2)",
    "ROUND function expects {[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE]}, but got [DOUBLE,INTEGER,INTEGER]"
)]
fn ppl_refuses_a_wrong_number_of_arguments(#[case] text: &str, #[case] details: &str) {
    let found = run(text, Dialect::Ppl).map_err(|error| error.details);

    assert_eq!(found, Err(details.to_owned()));
}
