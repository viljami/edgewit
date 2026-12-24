//! The `order` of the buckets of a `terms`, a `multi_terms` or a histogram.

use super::{
    body::{mistyped, refused},
    request::Order,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

/// The `order` that `field` of an aggregation of the type `agg` gives: one entry, or a list of them.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for what is no order.
pub fn parse(agg: &str, field: &Field) -> Result<Vec<Order>, IndexError> {
    let entries = match &field.value.kind {
        Kind::Object(_) => std::slice::from_ref(&field.value),
        Kind::Array(entries) => entries,
        _ => return Err(mistyped(agg, field)),
    };
    if entries.is_empty() {
        let why = IndexError::illegal_argument("Index 0 out of bounds for length 0");
        return Err(refused(agg, field, field.value.end, why));
    }
    entries.iter().map(|one| entry(agg, field, one)).collect()
}

/// One entry, whose last path is the one that counts.
fn entry(agg: &str, field: &Field, entry: &Node) -> Result<Order, IndexError> {
    let unexpected = |node: &Node| {
        let why = format!("Unexpected token [{}] for [order]", node.token());
        refused(agg, field, node.pos, IndexError::parsing(why, node.pos))
    };
    let mut order = None;
    for part in entry.fields().ok_or_else(|| unexpected(entry))? {
        let Some(direction) = part.value.as_str() else {
            return Err(unexpected(&part.value));
        };
        let ascending = match direction.to_ascii_lowercase().as_str() {
            "asc" => true,
            "desc" => false,
            _ => {
                let why = format!("Unknown order direction [{direction}]");
                let cause = IndexError::parsing(why, part.value.pos);
                return Err(refused(agg, field, part.value.pos, cause));
            }
        };
        order = Some(match part.name.as_str() {
            "_key" | "_term" | "_time" => Order::Key { ascending },
            "_count" => Order::Count { ascending },
            path => Order::Metric {
                path: path.to_owned(),
                ascending,
            },
        });
    }
    order.ok_or_else(|| {
        let why = "Must specify at least one field for [order]";
        refused(agg, field, entry.end, IndexError::parsing(why, entry.end))
    })
}

#[cfg(test)]
mod tests;
