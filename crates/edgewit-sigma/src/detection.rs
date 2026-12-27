//! The parts of a rule's `detection`, by their names: each is a set of fields that all have to be as it says, a list of
//! such sets, or words to look for in any field.

use serde_json::{Map, Value};

use crate::{
    Refused,
    expr::{Expr, Field, Is},
    log_type::Fields,
    value::{Test, Tests},
};

/// How deep lists go.
const DEEPEST: usize = 20;

/// The part `definition`; `common` has the names of the fields in the Elastic Common Schema.
///
/// # Errors
///
/// It is empty, or a value or modifier cannot be used.
pub fn parse(definition: &Value, common: &Fields) -> Result<Expr, Refused> {
    part(definition, common, DEEPEST)
}

fn part(definition: &Value, common: &Fields, depth: usize) -> Result<Expr, Refused> {
    let empty = || Refused::of("SigmaDetectionError", "Detection is empty");
    let depth = depth
        .checked_sub(1)
        .ok_or_else(|| Refused::of("SigmaDetectionError", "Detection is too deep"))?;
    match definition {
        Value::Object(fields) => of_fields(fields, common),
        Value::Array(parts) => {
            let parts = parts.iter().map(|definition| match definition {
                Value::Object(_) | Value::Array(_) => part(definition, common, depth),
                word => item("", word, common),
            });
            let parts: Vec<Expr> = parts.collect::<Result<_, _>>()?;
            if parts.is_empty() {
                return Err(empty());
            }
            Ok(Expr::any(parts))
        }
        Value::Null => Err(empty()),
        word => item("", word, common),
    }
}

fn of_fields(fields: &Map<String, Value>, common: &Fields) -> Result<Expr, Refused> {
    let items = fields.iter().map(|(key, value)| item(key, value, common));
    let mut items: Vec<Expr> = items.collect::<Result<_, _>>()?;
    match items.len() {
        0 => Err(Refused::of("SigmaDetectionError", "Detection is empty")),
        1 => Ok(items.remove(0)),
        _ => Ok(Expr::All(items)),
    }
}

/// That the field in `key`, which can have modifiers behind it, has one of the values in `value`, or all with `|all`.
fn item(key: &str, value: &Value, common: &Fields) -> Result<Expr, Refused> {
    let mut parts = key.split('|');
    let field = parts.next().filter(|name| !name.is_empty());
    let modifiers: Vec<&str> = parts.collect();
    let is_all = modifiers.contains(&"all");
    let modifiers: Vec<&str> = modifiers
        .into_iter()
        .filter(|name| *name != "all")
        .collect();
    let field = field.map(|name| Field {
        written: name.to_owned(),
        common: common.get(name).cloned(),
    });
    let nothing = [Value::Null];
    let values = match value {
        Value::Array(values) if values.is_empty() => &nothing,
        Value::Array(values) => values.as_slice(),
        value => std::slice::from_ref(value),
    };
    if field.is_none() && values.contains(&Value::Null) {
        return Err(Refused::of(
            "SigmaConditionError",
            "Null value must be bound to a field",
        ));
    }
    let is = |test| {
        Expr::Is(Is {
            field: field.clone(),
            test,
        })
    };
    let values = values.iter().map(|value| {
        let tests = tests(value, &modifiers)?;
        Ok(Expr::any(tests.into_iter().map(is).collect()))
    });
    let mut values: Vec<Expr> = values.collect::<Result<_, Refused>>()?;
    Ok(match values.len() {
        1 => values.remove(0),
        _ if is_all => Expr::All(values),
        _ => Expr::Any(values),
    })
}

/// What `value` and then the `modifiers` ask for.
fn tests(value: &Value, modifiers: &[&str]) -> Result<Tests, Refused> {
    let (mut tests, others) = match (modifiers.split_first(), value) {
        // Its backslashes and stars are its own.
        (Some((&"re", others)), Value::String(written)) => (vec![Test::regex(written)?], others),
        _ => (vec![Test::parse(value)?], modifiers),
    };
    for name in others {
        let is_first = modifiers.first() == Some(name);
        let changed = tests.into_iter().map(|test| test.modified(name, is_first));
        tests = changed.collect::<Result<Vec<_>, _>>()?.concat();
    }
    Ok(tests)
}
