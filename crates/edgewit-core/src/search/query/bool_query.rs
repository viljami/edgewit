//! The `bool` query's body.

use serde_json::Value;

use super::{Bool, Query, boost, object};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    suggest,
};

pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut query = Bool {
        boost: 1.0,
        ..Bool::default()
    };
    for field in object("bool", body)? {
        let clauses = match field.name.as_str() {
            "must" => &mut query.must,
            "should" => &mut query.should,
            "must_not" | "mustNot" => &mut query.must_not,
            "filter" => &mut query.filter,
            "minimum_should_match" => {
                query.minimum_should_match = Some(match field.value.to_value() {
                    Value::String(text) => text,
                    other => other.to_string(),
                });
                continue;
            }
            "boost" => {
                query.boost = boost("bool", &field.value)?;
                continue;
            }
            "_name" | "adjust_pure_negative" => continue,
            _ => {
                return Err(suggest::unknown_field("bool", field));
            }
        };
        let items = match &field.value.kind {
            Kind::Array(items) => items.iter().collect(),
            _ => vec![&field.value],
        };
        for item in items {
            let clause = super::parse(item).map_err(|err| {
                let pos = err.position().unwrap_or(item.pos);
                IndexError::x_content(
                    pos,
                    "bool",
                    &format!("failed to parse field [{}]", field.name),
                    Some(err),
                )
            })?;
            clauses.push(clause);
        }
    }
    Ok(Query::Bool(query))
}
