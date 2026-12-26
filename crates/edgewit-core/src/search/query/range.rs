//! The bounds of a `range` query.

use std::ops::Bound;

use serde_json::Value;

use super::{Query, boost, is_nothing, one_further, single_field, unsupported, unsupported_at};
use crate::{
    aggs::zone::Zone,
    date_format::check_given,
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    ranges::Relation,
    search::{compile::text, params},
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
        match param.name.as_str() {
            "gt" => range.gt = bound("lower", param)?,
            "gte" | "from" => range.gte = bound("lower", param)?,
            "lt" => range.lt = bound("upper", param)?,
            "lte" | "to" => range.lte = bound("upper", param)?,
            "format" => {
                let format = params::text(&param.value)?;
                check_given(&format)?;
                range.format = Some(format);
            }
            "boost" => range.boost = boost("range", &param.value)?,
            "time_zone" => {
                range.zone = Zone::of_query(&params::text(&param.value)?)?;
            }
            "relation" => range.relation = relation(&params::text(&param.value)?)?,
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

/// The `end` of a range that `param` gives; `None` for a `null`.
fn bound(end: &str, param: &Field) -> Result<Option<Value>, IndexError> {
    match &param.value.kind {
        Kind::Null => Ok(None),
        Kind::Object(params) if !params.is_empty() => Err(unsupported("range", &params[0])),
        Kind::Array(_) | Kind::Object(_) => {
            let Pos { line, col } = param.value.pos;
            let why = format!("invalid {end} bound for [range] query");
            Err(IndexError::parsing(why, Pos { line, col: col + 1 }))
        }
        _ => Ok(Some(param.value.to_value())),
    }
}

/// How the ranges of a document should lie to that of the query.
fn relation(given: &str) -> Result<Relation, IndexError> {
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
