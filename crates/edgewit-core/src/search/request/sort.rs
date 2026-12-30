//! `sort` of a search body (spec §5): fields, `_doc`, `_score`, `_index` and `_shard_doc`, each with its parameters,
//! and OpenSearch's errors for the rest.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use serde_json::Value;

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    suggest,
};
use nested::Given;

mod distance;
mod nested;
mod script;

pub use distance::{Away, Validation};
pub use nested::Among;
pub use script::SortScript;

/// One `sort` entry as given: a field (or `_doc`, `_score`, `_index`), its order and how its values are read.
#[derive(Debug, Clone, PartialEq)]
pub struct SortSpec {
    pub field: String,
    pub descending: bool,
    pub missing: Missing,
    /// `mode`; by default `min` ascending and `max` descending.
    pub mode: Option<SortMode>,
    /// `unmapped_type`: what an index without the field reads it as.
    pub unmapped_type: Option<String>,
    pub numeric_type: Option<NumericType>,
    /// For `_geo_distance`, what the places of the field are measured from.
    pub away: Option<Away>,
    /// The objects whose values count, for a field inside a `nested` one.
    pub among: Option<Among>,
    /// For `_script`, what gives the values.
    pub script: Option<Box<SortScript>>,
}

/// Where a document without a value goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    Last,
    First,
    /// It sorts as this string, number or boolean.
    As(Value),
}

/// What a document with several values sorts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Min,
    Max,
    Sum,
    Avg,
    Median,
}

/// `numeric_type`: the type a numeric field's values are read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericType {
    Long,
    Double,
    Date,
    DateNanos,
}

impl SortSpec {
    /// A sort on `field` with no parameter but its order.
    #[must_use]
    pub fn new(field: &str, descending: bool) -> Self {
        Self {
            field: field.to_owned(),
            descending,
            missing: Missing::Last,
            mode: None,
            unmapped_type: None,
            numeric_type: None,
            away: None,
            among: None,
            script: None,
        }
    }

    /// The entry a bare name stands for: `_score` puts the best first.
    fn named(field: &str) -> Self {
        Self::new(field, field == "_score")
    }
}

/// Whether the hits come in the order of a search without `sort`, for which OpenSearch also takes `_score` alone.
#[must_use]
pub fn is_default(sort: &[SortSpec]) -> bool {
    sort.len() < 2 && is_best_first(sort)
}

/// Whether the hits with the best scores come first, so that OpenSearch knows the best without looking for it.
pub(super) fn is_best_first(sort: &[SortSpec]) -> bool {
    sort.first()
        .is_none_or(|spec| spec.field == "_score" && spec.descending)
}

/// The body's `sort`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown parameter or a bad value, `parsing_exception` for `null`,
/// and `illegal_argument_exception` for an order or an entry it cannot read, and for what Edgewit does not support.
pub fn parse(field: &Field) -> Result<Vec<SortSpec>, IndexError> {
    let mut specs = Vec::new();
    match &field.value.kind {
        Kind::Array(items) => {
            for item in items {
                match &item.kind {
                    Kind::String(name) => specs.push(SortSpec::named(name)),
                    Kind::Object(fields) => entries(fields, item, &mut specs)?,
                    _ => {
                        return Err(IndexError::illegal_argument(
                            "malformed sort format, within the sort array, an object, or an actual string are allowed",
                        ));
                    }
                }
            }
        }
        Kind::Object(fields) => entries(fields, &field.value, &mut specs)?,
        Kind::Null => return Err(super::unknown_key(field)),
        Kind::String(name) => specs.push(SortSpec::named(name)),
        Kind::Bool(_) | Kind::Number(_) => {
            specs.push(SortSpec::named(&field.value.to_value().to_string()));
        }
    }
    Ok(specs)
}

/// The entries of one object, a field each.
fn entries(fields: &[Field], object: &Node, specs: &mut Vec<SortSpec>) -> Result<(), IndexError> {
    for (at, field) in fields.iter().enumerate() {
        match (field.name.as_str(), &field.value.kind) {
            // A name with only an order is a field's.
            ("_geo_distance" | "_geoDistance", Kind::String(_)) => {}
            ("_geo_distance" | "_geoDistance", _) => {
                specs.push(distance::parse(field)?);
                continue;
            }
            ("_script", Kind::Object(_)) => {
                specs.push(script::parse(field)?);
                continue;
            }
            _ => {}
        }
        let mut spec = SortSpec::named(&field.name);
        match &field.value.kind {
            Kind::String(order) => spec.descending = descending(order)?,
            Kind::Object(params) => {
                let mut given = Given::default();
                for param in params {
                    parameter(&mut spec, &mut given, param)?;
                }
                spec.among = given.among();
            }
            _ => {
                let (pos, token) = after(&field.value, fields.get(at + 1), object);
                return Err(IndexError::x_content(
                    pos,
                    parser(&field.name),
                    &format!("Expected START_OBJECT but was: {token}"),
                    None,
                ));
            }
        }
        specs.push(spec);
    }
    Ok(())
}

/// The token OpenSearch's parser names for a `value` that is no object: the one after it, or the first in an array.
fn after(
    value: &Node,
    next: Option<&Field>,
    object: &Node,
) -> (crate::json_tree::Pos, &'static str) {
    match (&value.kind, next) {
        (Kind::Array(items), _) => items
            .first()
            .map_or((value.end, "END_ARRAY"), |first| (first.pos, first.token())),
        (_, Some(next)) => (next.pos, "FIELD_NAME"),
        (_, None) => (object.end, "END_OBJECT"),
    }
}

/// The name OpenSearch gives the parser of an entry's parameters.
fn parser(field: &str) -> &str {
    match field {
        "_score" | "_shard_doc" => field,
        _ => "field_sort",
    }
}

/// The parameters of a field's entry; `_score` and `_shard_doc` take `order` alone.
const PARAMETERS: [&str; 8] = [
    "missing",
    "unmapped_type",
    "order",
    "mode",
    "nested_path",
    "nested_filter",
    "nested",
    "numeric_type",
];

fn parameter(spec: &mut SortSpec, given: &mut Given, param: &Field) -> Result<(), IndexError> {
    let parser = parser(&spec.field).to_owned();
    let name = param.name.as_str();
    let candidates = if parser == "field_sort" {
        &PARAMETERS[..]
    } else {
        &["order"]
    };
    if !candidates.contains(&name) {
        let what = format!(
            "unknown field [{name}]{}",
            suggest::did_you_mean(name, candidates)
        );
        return Err(IndexError::x_content(param.pos, &parser, &what, None));
    }
    let refused = |what: &str, cause| IndexError::x_content(param.value.pos, &parser, what, cause);
    let wrong_type = || {
        let token = param.value.token();
        refused(
            &format!("{name} doesn't support values of type: {token}"),
            None,
        )
    };
    let failed = |cause| refused(&format!("failed to parse field [{name}]"), Some(cause));
    if name == "missing" {
        spec.missing = match &param.value.kind {
            Kind::Array(_) | Kind::Object(_) => return Err(wrong_type()),
            Kind::Null => Missing::Last,
            Kind::String(text) if text == "_last" => Missing::Last,
            Kind::String(text) if text == "_first" => Missing::First,
            _ => Missing::As(param.value.to_value()),
        };
        return Ok(());
    }
    match (name, &param.value.kind) {
        ("nested" | "nested_filter", Kind::Object(_)) | ("nested_path", Kind::String(_)) => {
            given.take(param, nested::filter).map_err(|refused| {
                let (pos, cause) = *refused;
                let what = format!("failed to parse field [{name}]");
                IndexError::x_content(pos, &parser, &what, Some(cause))
            })?;
            return Ok(());
        }
        ("nested" | "nested_filter" | "nested_path", _) => return Err(wrong_type()),
        _ => {}
    }
    let text = param.value.as_str().ok_or_else(wrong_type)?;
    match name {
        "order" => spec.descending = descending(text).map_err(failed)?,
        "mode" => spec.mode = Some(mode(text).map_err(failed)?),
        "numeric_type" => spec.numeric_type = Some(numeric_type(text).map_err(failed)?),
        _ => spec.unmapped_type = Some(text.to_owned()),
    }
    Ok(())
}

fn descending(order: &str) -> Result<bool, IndexError> {
    match order.to_ascii_lowercase().as_str() {
        "asc" => Ok(false),
        "desc" => Ok(true),
        _ => Err(IndexError::illegal_argument(format!(
            "No enum constant org.opensearch.search.sort.SortOrder.{}",
            order.to_ascii_uppercase()
        ))),
    }
}

fn mode(text: &str) -> Result<SortMode, IndexError> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "min" => SortMode::Min,
        "max" => SortMode::Max,
        "sum" => SortMode::Sum,
        "avg" => SortMode::Avg,
        "median" => SortMode::Median,
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "Unknown SortMode [{text}]"
            )));
        }
    })
}

fn numeric_type(text: &str) -> Result<NumericType, IndexError> {
    let name = text.to_lowercase();
    Ok(match name.as_str() {
        "long" => NumericType::Long,
        "double" => NumericType::Double,
        "date" => NumericType::Date,
        "date_nanos" => NumericType::DateNanos,
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "invalid value for [numeric_type], must be [long, double, date, date_nanos], got {name}"
            )));
        }
    })
}

#[cfg(test)]
mod tests;
