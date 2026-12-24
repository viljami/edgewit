//! The type of an expression's values, and the errors of a function given arguments it does not take.

use serde_json::Value;

use super::{Arith, Dialect, Expr};
use crate::{mapping::FieldType, sql::SqlError};

const STRING: &str = "{[STRING]}";
const NUMBER: &str = "{[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE]}";
const NUMBERS: &str =
    "{[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}";

/// The type of `expr`'s values in `dialect`, with `field` the type of a field.
///
/// # Errors
///
/// What `field` answers for a field, a function or operator given arguments it does not take, and in SQL an
/// unknown function.
pub fn kind(
    expr: &Expr,
    dialect: Dialect,
    field: &dyn Fn(&str) -> Result<FieldType, SqlError>,
) -> Result<FieldType, SqlError> {
    let of = |inner: &Expr| kind(inner, dialect, field);
    match expr {
        Expr::Field(name) => field(name),
        Expr::Literal(value) => Ok(match value {
            Value::Number(number) if number.is_f64() => FieldType::Double,
            Value::Number(_) => FieldType::Integer,
            Value::Bool(_) => FieldType::Boolean,
            _ => FieldType::Keyword,
        }),
        Expr::Negate(inner) => {
            let inner = of(inner)?;
            if rank(&inner).is_some() {
                Ok(inner)
            } else {
                Err(mismatch(dialect, "-", NUMBER, &[inner]))
            }
        }
        Expr::Arith(op, left, right) => arith(*op, dialect, &of(left)?, &of(right)?),
        Expr::Compare(_, left, right) => {
            of(left)?;
            of(right)?;
            Ok(FieldType::Boolean)
        }
        Expr::Call(name, args) => {
            let kinds = args.iter().map(of).collect::<Result<Vec<_>, _>>()?;
            call(name, dialect, &kinds)
        }
    }
}

/// The type of `left op right`: the wider of the two; in PPL a `long` for `+`, `-` and `*` of whole numbers. PPL
/// answers `null` (a `double`) for an operand that is no number, where SQL refuses it.
fn arith(
    op: Arith,
    dialect: Dialect,
    left: &FieldType,
    right: &FieldType,
) -> Result<FieldType, SqlError> {
    let (Some(low), Some(high)) = (rank(left), rank(right)) else {
        return match dialect {
            Dialect::Sql => Err(mismatch(
                dialect,
                op.symbol(),
                NUMBERS,
                &[left.clone(), right.clone()],
            )),
            Dialect::Ppl => Ok(FieldType::Double),
        };
    };
    let whole = low.max(high) <= 3;
    if dialect == Dialect::Ppl && whole && matches!(op, Arith::Add | Arith::Sub | Arith::Mul) {
        return Ok(FieldType::Long);
    }
    Ok(wider(left, right))
}

fn call(name: &str, dialect: Dialect, kinds: &[FieldType]) -> Result<FieldType, SqlError> {
    let strings = |count: usize| kinds.len() == count && kinds.iter().all(is_string);
    let numbers =
        |count: usize| kinds.len() == count && kinds.iter().all(|kind| rank(kind).is_some());
    let fail = |expected: &str| Err(mismatch(dialect, name, expected, kinds));
    match name {
        "upper" | "lower" | "trim" | "ltrim" | "rtrim" if strings(1) => Ok(FieldType::Keyword),
        "length" if strings(1) => Ok(FieldType::Integer),
        "upper" | "lower" | "trim" | "ltrim" | "rtrim" | "length" => fail(STRING),
        "concat" => match kinds.iter().find(|kind| !is_string(kind)) {
            None if !kinds.is_empty() => Ok(FieldType::Keyword),
            Some(other) if dialect == Dialect::Sql => Err(SqlError {
                status: 400,
                kind: "ExpressionEvaluationException".to_owned(),
                reason: "Invalid SQL query".to_owned(),
                details: format!(
                    "invalid to get stringValue from value of type {}",
                    core_name(other)
                ),
            }),
            _ => fail("{[STRING...]}"),
        },
        "substring" | "substr"
            if (2..=3).contains(&kinds.len())
                && is_string(&kinds[0])
                && kinds[1..].iter().all(is_whole) =>
        {
            Ok(FieldType::Keyword)
        }
        "substring" | "substr" => fail("{[STRING,INTEGER],[STRING,INTEGER,INTEGER]}"),
        "abs" if numbers(1) => Ok(kinds[0].clone()),
        "ceil" | "ceiling" | "floor" if numbers(1) => Ok(match dialect {
            Dialect::Sql => FieldType::Long,
            Dialect::Ppl => kinds[0].clone(),
        }),
        "round" if numbers(1) || (numbers(2) && is_whole(&kinds[1])) => {
            Ok(match (dialect, is_whole(&kinds[0])) {
                (Dialect::Sql, true) => FieldType::Long,
                (Dialect::Sql, false) => FieldType::Double,
                (Dialect::Ppl, _) => kinds[0].clone(),
            })
        }
        "sqrt" if numbers(1) => Ok(FieldType::Double),
        "pow" | "power" if numbers(2) => Ok(FieldType::Double),
        "mod" if numbers(2) => Ok(wider(&kinds[0], &kinds[1])),
        // PPL answers `null` for a number function of something else.
        "abs" | "ceil" | "ceiling" | "floor" | "round" | "sqrt" | "pow" | "power" | "mod"
            if dialect == Dialect::Ppl && arity(name).contains(&kinds.len()) =>
        {
            Ok(FieldType::Double)
        }
        "abs" | "ceil" | "ceiling" | "floor" | "round" | "sqrt" => fail(NUMBER),
        "pow" | "power" | "mod" => fail(NUMBERS),
        "if" if kinds.len() == 3 && kinds[0] == FieldType::Boolean => {
            Ok(either(&kinds[1], &kinds[2]))
        }
        "if" => fail("{[BOOLEAN,ANY,ANY]}"),
        "ifnull" if kinds.len() == 2 => Ok(either(&kinds[0], &kinds[1])),
        "ifnull" => fail("{[ANY,ANY]}"),
        "isnull" | "isnotnull" if kinds.len() == 1 => Ok(FieldType::Boolean),
        "isnull" | "isnotnull" => fail("{[ANY]}"),
        _ => Err(SqlError {
            status: 400,
            kind: "UnsupportedOperationException".to_owned(),
            reason: "Invalid SQL query".to_owned(),
            details: format!("The following method is not supported in Schema: {name}"),
        }),
    }
}

/// How many arguments a number function takes.
fn arity(name: &str) -> std::ops::RangeInclusive<usize> {
    match name {
        "pow" | "power" | "mod" => 2..=2,
        "round" => 1..=2,
        _ => 1..=1,
    }
}

/// The error of the function `name` given arguments of the types `got`, where it takes `expected`.
fn mismatch(dialect: Dialect, name: &str, expected: &str, got: &[FieldType]) -> SqlError {
    let got = got.iter().map(core_name).collect::<Vec<_>>().join(",");
    let (reason, details) = match dialect {
        Dialect::Sql => (
            "Invalid SQL query".to_owned(),
            format!("{name} function expected {expected}, but got [{got}]"),
        ),
        Dialect::Ppl => {
            let message = format!(
                "{} function expects {expected}, but got [{got}]",
                name.to_ascii_uppercase()
            );
            (message.clone(), message)
        }
    };
    SqlError {
        status: 400,
        kind: "ExpressionEvaluationException".to_owned(),
        reason,
        details,
    }
}

/// The plugin's name of a type in its errors.
fn core_name(kind: &FieldType) -> &'static str {
    match kind {
        FieldType::Keyword | FieldType::Text(_) => "STRING",
        FieldType::Long => "LONG",
        FieldType::Integer => "INTEGER",
        FieldType::Short => "SHORT",
        FieldType::Byte => "BYTE",
        FieldType::UnsignedLong => "UNSIGNED_LONG",
        FieldType::Double | FieldType::ScaledFloat(_) => "DOUBLE",
        FieldType::Float | FieldType::HalfFloat => "FLOAT",
        FieldType::Boolean => "BOOLEAN",
        FieldType::Date(_) | FieldType::DateNanos(_) => "TIMESTAMP",
        FieldType::Ip => "IP",
        FieldType::GeoPoint => "GEO_POINT",
        FieldType::GeoShape(_) => "GEO_SHAPE",
        FieldType::Object(_) | FieldType::FlatObject => "STRUCT",
        FieldType::Binary(_) => "BINARY",
        FieldType::Knn(_) => "ARRAY",
        FieldType::Completion(_)
        | FieldType::Range(_)
        | FieldType::RankFeature
        | FieldType::RankFeatures => "UNKNOWN",
        FieldType::Alias(_) => "ALIAS",
        FieldType::Multi(_) => core_name(kind.main()),
    }
}

/// A number type's place from `byte` (0) to `double` (5), or `None` for no number.
fn rank(kind: &FieldType) -> Option<u8> {
    Some(match kind {
        FieldType::Byte => 0,
        FieldType::Short => 1,
        FieldType::Integer => 2,
        FieldType::Long => 3,
        FieldType::Float | FieldType::HalfFloat => 4,
        FieldType::Double | FieldType::ScaledFloat(_) => 5,
        _ => return None,
    })
}

fn wider(left: &FieldType, right: &FieldType) -> FieldType {
    if rank(right) > rank(left) {
        right.clone()
    } else {
        left.clone()
    }
}

/// The type of a value that is one of two: the wider of two numbers, else the first.
fn either(first: &FieldType, second: &FieldType) -> FieldType {
    if rank(first).is_some() && rank(second).is_some() {
        wider(first, second)
    } else {
        first.clone()
    }
}

fn is_whole(kind: &FieldType) -> bool {
    rank(kind).is_some_and(|rank| rank <= 3)
}

fn is_string(kind: &FieldType) -> bool {
    matches!(kind, FieldType::Keyword | FieldType::Text(_))
}
