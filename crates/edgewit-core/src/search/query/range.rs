//! The bounds of a `range` query.

use std::ops::Bound;

use serde_json::Value;

use super::{Query, boost, is_nothing, one_further, single_field, unsupported, unsupported_at};
use crate::{
    aggs::zone::Zone,
    date_format::check_given,
    error::IndexError,
    json_tree::{Field, Kind, Node},
    ranges::Relation,
    search::{compile::text, full_text},
};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Range {
    pub field: String,
    pub gt: Option<Value>,
    pub gte: Option<Value>,
    pub lt: Option<Value>,
    pub lte: Option<Value>,
    pub format: Option<String>,
    /// Of the dates without an offset; UTC when not given.
    pub zone: Zone,
    /// How the ranges of a range field lie to it; other fields have none.
    pub relation: Relation,
    pub boost: f32,
}

impl Range {
    /// Whether it has no bound, so that any value is in it.
    #[must_use]
    pub fn is_unbounded(&self) -> bool {
        [&self.gt, &self.gte, &self.lt, &self.lte]
            .iter()
            .all(|bound| bound.is_none())
    }

    /// The bounds as texts, for a field that compares its values as such.
    #[must_use]
    pub fn texts(&self) -> (Bound<String>, Bound<String>) {
        let bound = |included: &Option<Value>, excluded: &Option<Value>| match (included, excluded)
        {
            (_, Some(value)) => Bound::Excluded(text(value)),
            (Some(value), None) => Bound::Included(text(value)),
            (None, None) => Bound::Unbounded,
        };
        (bound(&self.gte, &self.gt), bound(&self.lte, &self.lt))
    }
}

/// Parses `range`: the bounds of one field.
///
/// # Errors
///
/// OpenSearch's for an unknown parameter and for a bad value.
pub(super) fn range(body: &Node) -> Result<Query, IndexError> {
    let field = single_field("range", body)?;
    let params = match &field.value.kind {
        Kind::Object(params) => params,
        _ if is_nothing(&field.value) => {
            return Err(IndexError::illegal_argument("field name is null or empty"));
        }
        _ => {
            let pos = one_further(&field.value);
            return Err(unsupported_at("range", field, pos));
        }
    };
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
            "format" => {
                range.format = param.value.as_str().map(str::to_owned);
                range.format.as_deref().map_or(Ok(()), check_given)?;
            }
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
