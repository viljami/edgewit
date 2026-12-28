//! Checks calls of PPL's functions against the answers that OpenSearch gave on the same rows.

use serde_json::json;

use super::super::{Context, Dialect, bind, parse};
use crate::{
    mapping::FieldType,
    ppl,
    sql::{SqlError, lexer::tokens},
};

/// Computes each call of `cases` on three rows and compares it with the type and the value beside it, `each` row's where
/// they differ, or with the error.
pub fn calls(cases: &[(&str, &str)]) {
    let wrong: Vec<_> = cases
        .iter()
        .map(|(call, expected)| (*call, *expected, row_answers(call)))
        .filter(|(_, expected, found)| expected != found)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn row_answers(call: &str) -> String {
    let rows = [
        json!({"id": 1, "n": 5, "k": "blue", "tags": ["x", "y"], "ip": "10.1.1.1",
               "ts": "2024-01-02 03:04:05", "j": "{\"a\":{\"b\":1}}"}),
        json!({"id": 2, "k": "", "tags": "z", "ip": "192.168.0.1", "ts": "2024-07-02 13:04:05.123", "j": "[1,2]"}),
        json!({"id": 3, "n": -7}),
    ];
    let field = |name: &str| {
        let kind = match name {
            "id" => FieldType::Integer,
            "n" => FieldType::Long,
            "k" | "tags" | "j" => FieldType::Keyword,
            "ip" => FieldType::Ip,
            "ts" => FieldType::Date(None),
            _ => return Err(ppl::field_not_found(name)),
        };
        Ok(kind.into())
    };
    let found = || {
        let tokens = tokens(call).unwrap_or_default();
        let expr = parse(&tokens, &mut 0, Dialect::Ppl, |_| false)
            .map_err(|at| SqlError::semantic(format!("not read at {at}")))?;
        let bound = bind(&expr, Dialect::Ppl, &field)?;
        let context = Context::new(Dialect::Ppl);
        let values = rows
            .iter()
            .map(|row| bound.evaluate(&context, &|name| row[name].clone()));
        let values = values.collect::<Result<Vec<_>, _>>()?;
        Ok::<_, SqlError>((ppl::type_name(&bound.kind), values))
    };
    match found() {
        Ok((name, values)) if values.iter().all(|value| *value == values[0]) => {
            format!("{name} {}", values[0])
        }
        Ok((name, values)) => format!("{name} {}", json!({ "each": values })),
        Err(error) => format!("{}: {}", error.kind, error.details),
    }
}
