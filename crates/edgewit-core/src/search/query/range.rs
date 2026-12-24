//! Parses the query `range`.

use super::{Query, Range, boost, object, single_field, unsupported};
use crate::{
    aggs::zone::Zone,
    error::IndexError,
    json_tree::{Field, Kind, Node},
    ranges::Relation,
    search::full_text,
};

pub(super) fn parse(body: &Node) -> Result<Query, IndexError> {
    let field = single_field("range", body)?;
    let params = object("range", &field.value)?;
    let mut range = Range {
        field: field.name.clone(),
        boost: 1.0,
        ..Range::default()
    };
    // The bounds that `from` and `to` give are in the range unless these say otherwise.
    let mut is_in = [true, true];
    for param in params {
        let value = || match &param.value.kind {
            Kind::Null => None,
            _ => Some(param.value.to_value()),
        };
        match param.name.as_str() {
            "gt" => range.gt = value(),
            "gte" | "from" => range.gte = value(),
            "lt" => range.lt = value(),
            "lte" | "to" => range.lte = value(),
            "format" => range.format = param.value.as_str().map(str::to_owned),
            "boost" => range.boost = boost("range", &param.value)?,
            "time_zone" => {
                let id = full_text::no_null("range", param)?;
                range.zone = Zone::of_query(&full_text::text(id))?;
            }
            "relation" => range.relation = relation(param)?,
            "include_lower" => is_in[0] = param.value.to_value() != false,
            "include_upper" => is_in[1] = param.value.to_value() != false,
            "_name" => {}
            _ => return Err(unsupported("range", param)),
        }
    }
    if !is_in[0] {
        range.gt = range.gt.or(range.gte.take());
    }
    if !is_in[1] {
        range.lt = range.lt.or(range.lte.take());
    }
    Ok(Query::Range(range))
}

/// How the ranges of a document should lie to that of the query.
fn relation(param: &Field) -> Result<Relation, IndexError> {
    let given = full_text::text(full_text::no_null("range", param)?);
    Ok(match given.to_lowercase().as_str() {
        "intersects" => Relation::Intersects,
        "within" => Relation::Within,
        "contains" => Relation::Contains,
        "disjoint" => {
            return Err(IndexError::illegal_argument(format!(
                "[range] query does not support relation [{given}]"
            )));
        }
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "{given} is not a valid relation"
            )));
        }
    })
}
