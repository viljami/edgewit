//! A `SELECT` as the search it runs (ADR 0046): its condition as a query, its order as a sort, `LIMIT` and `OFFSET`
//! as `size` and `from`, as the SQL plugin pushes them down to OpenSearch.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    parser::{Condition, Op, Order, Select},
};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
};

/// The most rows a statement answers: OpenSearch's result window.
pub const MAX_ROWS: u64 = 10_000;

/// The search body of `select` on an index with `mappings`.
///
/// # Errors
///
/// A field the index does not have, or an order by a `text` field without a `keyword` multi-field.
pub fn body(select: &Select, mappings: &Mappings) -> Result<Value, SqlError> {
    let query = query(select, mappings)?;
    let sort = select
        .order
        .iter()
        .map(|order| self::order(order, mappings))
        .collect::<Result<Vec<_>, _>>()?;
    let room = MAX_ROWS.saturating_sub(select.offset);
    let size = select.limit.map_or(room, |limit| limit.min(room));
    let mut body = json!({"query": query, "from": select.offset, "size": size});
    if !sort.is_empty() {
        body["sort"] = Value::Array(sort);
    }
    Ok(body)
}

/// The query of `select`'s `WHERE`, or `match_all` without one.
///
/// # Errors
///
/// A field the index does not have.
pub fn query(select: &Select, mappings: &Mappings) -> Result<Value, SqlError> {
    match &select.filter {
        Some(condition) => self::condition(condition, mappings),
        None => Ok(json!({"match_all": {}})),
    }
}

fn condition(condition: &Condition, mappings: &Mappings) -> Result<Value, SqlError> {
    Ok(match condition {
        Condition::And(..) => json!({"bool": {"filter": chain(condition, true, mappings)?}}),
        Condition::Or(..) => json!({"bool": {
            "should": chain(condition, false, mappings)?,
            "minimum_should_match": 1,
        }}),
        Condition::Not(inner) => not(self::condition(inner, mappings)?),
        Condition::Compare { field, op, value } => {
            let field = exact(field, mappings)?;
            match op {
                Op::Eq => json!({"term": {field: value}}),
                // Rows without the field are no answer to `!=`, as SQL's NULL compares to nothing.
                Op::Ne => json!({"bool": {
                    "filter": [{"exists": {"field": field}}],
                    "must_not": [{"term": {field: value}}],
                }}),
                Op::Lt => range(&field, "lt", value),
                Op::Le => range(&field, "lte", value),
                Op::Gt => range(&field, "gt", value),
                Op::Ge => range(&field, "gte", value),
            }
        }
        Condition::In {
            field,
            values,
            negated,
        } => negated_if(
            *negated,
            json!({"terms": {exact(field, mappings)?: values}}),
        ),
        Condition::Between {
            field,
            low,
            high,
            negated,
        } => negated_if(
            *negated,
            json!({"range": {exact(field, mappings)?: {"gte": low, "lte": high}}}),
        ),
        Condition::Like {
            field,
            pattern,
            negated,
        } => {
            known(field, mappings)?;
            let wildcard = json!({"wildcard": {field: {"value": wildcard(pattern), "case_insensitive": true}}});
            negated_if(*negated, wildcard)
        }
        Condition::Null { field, negated } => {
            known(field, mappings)?;
            let exists = json!({"exists": {"field": field}});
            if *negated { exists } else { not(exists) }
        }
    })
}

/// The queries of a chain of `AND`s (`and`) or of `OR`s, in order, as the clauses of one `bool`. A chain parses as a
/// nested pair per operator; one `bool` each would nest the query past the JSON depth a search body may have.
fn chain(condition: &Condition, and: bool, mappings: &Mappings) -> Result<Vec<Value>, SqlError> {
    let mut operands = Vec::new();
    let mut rest = condition;
    while let (Condition::And(left, right), true) | (Condition::Or(left, right), false) =
        (rest, and)
    {
        operands.push(right.as_ref());
        rest = left;
    }
    operands.push(rest);
    operands
        .into_iter()
        .rev()
        .map(|operand| self::condition(operand, mappings))
        .collect()
}

fn range(field: &str, bound: &str, value: &Value) -> Value {
    let mut bounds = Map::new();
    bounds.insert(bound.to_owned(), value.clone());
    json!({"range": {field: bounds}})
}

fn not(query: Value) -> Value {
    json!({"bool": {"must_not": Value::Array(vec![query])}})
}

fn negated_if(negated: bool, query: Value) -> Value {
    if negated { not(query) } else { query }
}

/// SQL's `LIKE` pattern as a wildcard: `%` any run, `_` one character, `\` escaping either.
fn wildcard(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => out.push('*'),
            '_' => out.push('?'),
            '\\' => {
                if let Some(next) = chars.next() {
                    if matches!(next, '*' | '?') {
                        out.push('\\');
                    }
                    out.push(next);
                }
            }
            '*' | '?' => {
                out.push('\\');
                out.push(c);
            }
            other => out.push(other),
        }
    }
    out
}

fn order(order: &Order, mappings: &Mappings) -> Result<Value, SqlError> {
    let field = exact(&order.field, mappings)?;
    if matches!(fields::lookup(mappings, &field), Some(FieldType::Text(_))) {
        return Err(SqlError::unsupported(&format!(
            "An order by the text field [{field}]"
        )));
    }
    Ok(json!({field: {
        "order": if order.ascending { "asc" } else { "desc" },
        "missing": if order.nulls_first { "_first" } else { "_last" },
    }}))
}

fn known<'a>(field: &str, mappings: &'a Mappings) -> Result<&'a FieldType, SqlError> {
    fields::lookup(mappings, field).ok_or_else(|| SqlError::unknown_field(field))
}

/// The field an exact comparison reads: a `text` field's `keyword` multi-field when it has one, as the SQL plugin
/// compares text, else the field itself.
pub(super) fn exact(field: &str, mappings: &Mappings) -> Result<String, SqlError> {
    match known(field, mappings)? {
        FieldType::Text(text) => Ok(text
            .fields
            .iter()
            .find(|(_, kind)| matches!(kind, FieldType::Keyword))
            .map_or_else(|| field.to_owned(), |(name, _)| format!("{field}.{name}"))),
        _ => Ok(field.to_owned()),
    }
}

#[cfg(test)]
mod tests;
