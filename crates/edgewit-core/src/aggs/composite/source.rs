//! One source of a `composite`: where its values come from, and how they order the buckets.

use std::cmp::Ordering;

use serde_json::Value;

use super::value_order;
use crate::{
    aggs::{
        body,
        request::{AggKind, Order, Scoring, Source},
    },
    error::IndexError,
    json_tree::{Field, Kind, Node},
    suggest,
};

/// One source: its name, its aggregation, and the order of its values.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSpec {
    pub name: String,
    pub kind: AggKind,
    pub source: Source,
    pub descending: bool,
    /// Where the documents without a value come, when they have a bucket: `missing_bucket`.
    pub missing: Option<MissingOrder>,
    /// Whether it has a `missing_order` without `missing_bucket`, which a shard refuses.
    pub is_order_alone: bool,
}

/// Where the bucket of the documents without a value comes among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingOrder {
    /// Before the lowest value.
    Default,
    First,
    Last,
}

impl MissingOrder {
    fn parse(agg: &str, field: &Field) -> Result<Self, IndexError> {
        constant(
            (agg, field),
            "aggregations.bucket.missing.MissingOrder",
            &[
                ("DEFAULT", Self::Default),
                ("FIRST", Self::First),
                ("LAST", Self::Last),
            ],
        )
    }
}

/// `order`: whether the values go down.
fn is_descending(agg: &str, field: &Field) -> Result<bool, IndexError> {
    constant(
        (agg, field),
        "sort.SortOrder",
        &[("ASC", false), ("DESC", true)],
    )
}

/// The one of `known` that `field` of the source `agg` names, in any case.
///
/// # Errors
///
/// OpenSearch's error for a constant that its enum `class` does not have.
fn constant<T: Copy>(
    (agg, field): (&str, &Field),
    class: &str,
    known: &[(&str, T)],
) -> Result<T, IndexError> {
    let name = body::text(agg, field)?.to_uppercase();
    let found = known.iter().find(|(constant, _)| *constant == name);
    found.map(|(_, value)| *value).ok_or_else(|| {
        let why = format!("No enum constant org.opensearch.search.{class}.{name}");
        body::invalid_in(agg, field, field, IndexError::illegal_argument(why))
    })
}

impl SourceSpec {
    /// Orders two values of this source, `null` for a document without one.
    #[must_use]
    pub fn compare(&self, a: Option<&Value>, b: Option<&Value>) -> Ordering {
        let is_null = |value: Option<&Value>| value.is_none_or(Value::is_null);
        self.directed(value_order(a, b), is_null(a) || is_null(b))
    }

    /// `order`, of two values from the least, none before any, as the buckets stand; `has_null` when one is none.
    #[must_use]
    pub fn directed(&self, order: Ordering, has_null: bool) -> Ordering {
        let nulls_first = match self.missing {
            Some(MissingOrder::First) => true,
            Some(MissingOrder::Last) => false,
            _ => !self.descending,
        };
        let is_ascending = if has_null {
            nulls_first
        } else {
            !self.descending
        };
        if is_ascending { order } else { order.reverse() }
    }

    /// Refuses a page after `value`, which no bucket of this source can have.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for no value, for a `null` without `missing_bucket`, and for a list or an object.
    pub fn check_after(&self, value: Option<&Value>) -> Result<(), IndexError> {
        let name = &self.name;
        match value {
            None => Err(IndexError::illegal_argument(format!(
                "Missing value for [after.{name}]"
            ))),
            Some(Value::Null) if self.missing.is_none() => Err(self.incomparable("null")),
            Some(Value::Array(_)) => Err(self.incomparable("ArrayList")),
            Some(Value::Object(_)) => Err(self.incomparable("HashMap")),
            Some(_) => Ok(()),
        }
    }

    fn incomparable(&self, class: &str) -> IndexError {
        let name = &self.name;
        IndexError::illegal_argument(format!(
            "Invalid value for [after.{name}], expected comparable, got [{class}]"
        ))
    }
}

/// `missing_bucket`: a boolean, or one as text.
fn boolean(agg: &str, field: &Field) -> Result<bool, IndexError> {
    match &field.value.kind {
        Kind::Bool(value) => Ok(*value),
        Kind::String(text) => text.parse().map_err(|_| {
            let why =
                format!("Failed to parse value [{text}] as only [true] or [false] are allowed.");
            body::invalid_in(agg, field, field, IndexError::illegal_argument(why))
        }),
        _ => Err(body::mistyped(agg, field)),
    }
}

/// One entry of `sources`: `{"name": {"terms": {...}}}`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for a source of another type, or a parameter it does not take.
pub fn parse(sources: &Field, item: &Node) -> Result<SourceSpec, IndexError> {
    let invalid = || body::invalid("composite", sources);
    let [entry] = item.fields().ok_or_else(invalid)? else {
        return Err(invalid());
    };
    let [typed] = entry.value.fields().ok_or_else(invalid)? else {
        return Err(invalid());
    };
    let kind_name = typed.name.as_str();
    check_kind(typed)?;
    // `order` and those of `missing` belong to the source, not to its aggregation.
    let mut descending = false;
    let mut has_missing = false;
    let mut missing_order = MissingOrder::Default;
    let mut kept = Vec::new();
    for field in typed.value.fields().ok_or_else(invalid)? {
        match (field.name.as_str(), &field.value.kind) {
            ("order", _) => {
                descending = is_descending(kind_name, field)
                    .map_err(|cause| body::invalid_in("composite", sources, field, cause))?;
            }
            ("missing_bucket", _) => {
                has_missing = boolean(kind_name, field)
                    .map_err(|cause| body::invalid_in("composite", sources, field, cause))?;
            }
            ("missing_order", _) => {
                missing_order = MissingOrder::parse(kind_name, field)
                    .map_err(|cause| body::invalid_in("composite", sources, field, cause))?;
            }
            (name, _) if !takes(kind_name, name) => {
                let fields = suggest::known::source(kind_name);
                let cause = suggest::unknown_among(kind_name, field, &fields);
                return Err(body::invalid_in("composite", sources, field, cause));
            }
            ("script", _) => {
                let script = body::script(kind_name, field);
                script.map_err(|cause| body::invalid_in("composite", sources, field, cause))?;
                // OpenSearch forgets the one beside a point.
                if kind_name != "geotile_grid" {
                    kept.push(field.clone());
                }
            }
            _ => kept.push(field.clone()),
        }
    }
    let node = Node {
        kind: Kind::Object(kept),
        ..typed.value.clone()
    };
    let read = |node: &Node| body::body(kind_name, &entry.name, node);
    let (mut kind, mut source) = read(&node).map_err(|cause| {
        // Named as the parameter that is refused when it stands alone.
        let alone = |field: &&Field| {
            read(&Node {
                kind: Kind::Object(vec![(*field).clone()]),
                ..typed.value.clone()
            })
        };
        let given = node.fields().unwrap_or_default();
        match given
            .iter()
            .find(|field| alone(field).is_err_and(|why| why == cause))
        {
            Some(field) => body::invalid_in("composite", sources, field, cause),
            None => cause,
        }
    })?;
    match &mut kind {
        AggKind::Terms {
            size,
            min_doc_count,
            order,
            ..
        } => {
            *size = usize::MAX;
            *min_doc_count = 1;
            *order = vec![Order::Key { ascending: true }];
        }
        AggKind::Histogram { frame, .. } | AggKind::DateHistogram { frame, .. } => {
            frame.min_doc_count = 1;
        }
        AggKind::Grid(cells) => cells.is_source = true,
        _ => {}
    }
    source.has_missing = has_missing;
    source.scoring = Scoring::Refused;
    Ok(SourceSpec {
        name: entry.name.clone(),
        kind,
        source,
        descending,
        missing: has_missing.then_some(missing_order),
        is_order_alone: !has_missing && missing_order != MissingOrder::Default,
    })
}

/// Refuses `source` if its name is that of no type of a source.
fn check_kind(source: &Field) -> Result<(), IndexError> {
    let (kind, pos) = (source.name.as_str(), source.value.pos);
    if matches!(
        kind,
        "terms" | "histogram" | "date_histogram" | "geotile_grid"
    ) {
        return Ok(());
    }
    let cause = IndexError::parsing(format!("invalid source type: {kind}"), pos);
    let what = "failed to parse field [sources]";
    Err(IndexError::x_content(pos, "composite", what, Some(cause)))
}

/// Whether a source of the type `kind` has the parameter `name`, besides those above.
fn takes(kind: &str, name: &str) -> bool {
    match name {
        "field" | "script" | "order" | "missing_bucket" | "missing_order" | "value_type" => true,
        "interval" => matches!(kind, "histogram" | "date_histogram"),
        "precision" | "bounds" => kind == "geotile_grid",
        "format" | "calendar_interval" | "fixed_interval" | "offset" | "time_zone" => {
            kind == "date_histogram"
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
