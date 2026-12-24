//! `CAST`, and the arguments a function takes as another type.

use super::{
    Dialect,
    eval::{Bad, Context},
    value::Val,
};
use crate::sql::kind::Kind;

/// The type `CAST(... AS name)` turns a value into, `None` for one the plugin does not cast to.
pub fn target(name: &str) -> Option<Kind> {
    let core = match name {
        "int" | "integer" => "INTEGER",
        "long" => "LONG",
        "double" => "DOUBLE",
        "float" => "FLOAT",
        "string" => "STRING",
        "boolean" => "BOOLEAN",
        "date" => "DATE",
        "time" => "TIME",
        "timestamp" => "TIMESTAMP",
        "ip" => "IP",
        _ => return None,
    };
    Kind::of_core(core)
}

/// The types a value cast to `target` may have, as the plugin's errors list them, or `None` for any.
pub fn sources(target: &Kind) -> Option<&'static str> {
    Some(match target.core() {
        "INTEGER" | "LONG" | "DOUBLE" | "FLOAT" => "{[STRING],[DOUBLE],[BOOLEAN],[UNDEFINED]}",
        "BOOLEAN" => "{[STRING],[DOUBLE],[BOOLEAN]}",
        "DATE" => "{[STRING],[TIMESTAMP],[DATE]}",
        "TIME" | "TIMESTAMP" => "{[STRING],[TIMESTAMP],[DATE],[TIME]}",
        "IP" => "{[STRING],[IP]}",
        _ => return None,
    })
}

/// `value` as one of the type `kind`.
pub fn cast(context: &Context, value: Val, kind: &Kind) -> Result<Val, Bad> {
    if value.is_null() {
        return Ok(Val::Null);
    }
    Ok(match kind.core() {
        "BYTE" | "SHORT" | "INTEGER" | "LONG" => match &value {
            Val::Bool(value) => i64::from(*value).into(),
            Val::Text(text) => parsed(context, text, text.trim().parse::<i64>().ok())?,
            other => match (other.whole(), kind.core(), context.dialect) {
                // SQL keeps the low 32 bits, as Java does.
                (Some(whole), "INTEGER", Dialect::Sql) => {
                    i64::from(num_traits::AsPrimitive::<i32>::as_(whole)).into()
                }
                (Some(whole), "INTEGER", Dialect::Ppl) => {
                    i32::try_from(whole).ok().map(i64::from).into()
                }
                (whole, ..) => whole.into(),
            },
        },
        "FLOAT" | "DOUBLE" => match &value {
            Val::Bool(value) => Val::Real(if *value { 1.0 } else { 0.0 }),
            Val::Text(text) => parsed(
                context,
                text,
                text.trim().parse::<f64>().ok().map(Val::real),
            )?,
            other => other.number().map_or(Val::Null, Val::Real),
        },
        "STRING" => match (&value, context.dialect) {
            (Val::Bool(value), Dialect::Ppl) => value.to_string().to_uppercase().into(),
            _ => value.text().into(),
        },
        "BOOLEAN" => match (&value, context.dialect) {
            (Val::Bool(value), _) => (*value).into(),
            (Val::Text(text), dialect) => match text.to_ascii_lowercase().as_str() {
                "true" => true.into(),
                "false" => false.into(),
                _ if dialect == Dialect::Ppl => Val::Null,
                _ => false.into(),
            },
            (other, _) => other.number().map(|number| number != 0.0).into(),
        },
        "DATE" => context.date(&value)?.into(),
        "TIME" => Context::time(&value)?.into(),
        "TIMESTAMP" => context.stamp(&value)?.into(),
        _ => value,
    })
}

/// The number `text` reads as; for text that is none, SQL's error or PPL's `NULL`.
fn parsed<T: Into<Val>>(context: &Context, text: &str, number: Option<T>) -> Result<Val, Bad> {
    if number.is_none() && context.dialect == Dialect::Sql {
        return Err(not_a_number(text));
    }
    Ok(number.into())
}

/// Java's error for text that reads as no number.
pub fn not_a_number(text: &str) -> Bad {
    Bad {
        kind: "NumberFormatException",
        message: format!("For input string: \"{text}\""),
    }
}

#[cfg(test)]
mod tests;
