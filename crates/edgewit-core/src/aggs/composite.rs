//! The `composite` aggregation (ADR 0035): buckets keyed by the values of several sources (`terms`, `histogram`,
//! `date_histogram`), ordered by those keys and paged with `after`. The engine never sees it as one: [`expand`] turns
//! it into a chain of its sources' own aggregations, one inside the other with the composite's sub-aggregations at
//! the bottom, and [`collapse`] turns the chain's buckets back into the composite's, sorted and paged.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::{
    body,
    pipeline::class,
    request::{Agg, AggKind, Order, Source},
};
use crate::{
    breaker,
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::column::Num,
};

/// OpenSearch's default `size`.
const DEFAULT_SIZE: usize = 10;
/// The most buckets one source of the chain keeps: OpenSearch's default `search.max_buckets`.
pub const SOURCE_BUCKETS: usize = 65_535;
/// The name of each aggregation of the chain below the first.
const CHAIN: &str = "\u{1}composite";

/// The name of the chain beside the `composite` called `name`.
#[must_use]
pub fn chain_of(name: &str) -> String {
    format!("{name}{CHAIN}")
}

impl Agg {
    /// Whether the request does not have it: a part of another one.
    #[must_use]
    pub fn is_internal(&self) -> bool {
        self.name.ends_with(CHAIN)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Composite {
    pub sources: Vec<SourceSpec>,
    pub size: usize,
    pub after: Option<Map<String, Value>>,
    /// Set when the chain runs a `multi_terms` (see [`multi_terms`](super::multi_terms)).
    pub multi: Option<super::multi_terms::MultiTerms>,
}

/// One source: its name, its aggregation, and the order of its values.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSpec {
    pub name: String,
    pub kind: AggKind,
    pub source: Source,
    pub descending: bool,
}

/// Parses a `composite` body.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown field, no sources, or a source of another type.
pub fn parse(node: &Node) -> Result<AggKind, IndexError> {
    let mut sources = Vec::new();
    let mut size = DEFAULT_SIZE;
    let mut after = None;
    for field in node.fields().unwrap_or_default() {
        match (field.name.as_str(), &field.value.kind) {
            ("sources", Kind::Array(items)) if items.is_empty() => {
                // OpenSearch fails where the array ends, once it builds the aggregation.
                return Err(IndexError::x_content(
                    field.value.end,
                    "composite",
                    "failed to parse field [sources]",
                    Some(IndexError::of(
                        crate::error::ErrorKind::XContentParseException,
                        "Failed to build [composite] after last required field arrived",
                    )),
                ));
            }
            ("sources", Kind::Array(items)) => {
                for item in items {
                    sources.push(source(field, item)?);
                }
            }
            ("size", Kind::Number(number)) => {
                size = number
                    .as_u64()
                    .and_then(|size| usize::try_from(size).ok())
                    .ok_or_else(|| body::invalid("composite", field))?;
            }
            ("after", Kind::Object(_)) => {
                let Value::Object(map) = field.value.to_value() else {
                    return Err(body::invalid("composite", field));
                };
                after = Some(map);
            }
            ("sources" | "size" | "after", _) => return Err(body::invalid("composite", field)),
            _ => return Err(body::unknown("composite", field)),
        }
    }
    if sources.is_empty() {
        return Err(IndexError::illegal_argument(
            "Required [sources] for the [composite] aggregation",
        ));
    }
    Ok(AggKind::Composite(Box::new(Composite {
        sources,
        size,
        after,
        multi: None,
    })))
}

/// One entry of `sources`: `{"name": {"terms": {...}}}`.
fn source(sources: &Field, item: &Node) -> Result<SourceSpec, IndexError> {
    let invalid = || body::invalid("composite", sources);
    let [entry] = item.fields().ok_or_else(invalid)? else {
        return Err(invalid());
    };
    let [typed] = entry.value.fields().ok_or_else(invalid)? else {
        return Err(invalid());
    };
    let kind_name = typed.name.as_str();
    if !matches!(kind_name, "terms" | "histogram" | "date_histogram") {
        return Err(IndexError::x_content(
            typed.value.pos,
            "composite",
            "failed to parse field [sources]",
            Some(IndexError::parsing(
                format!("invalid source type: {kind_name}"),
                typed.value.pos,
            )),
        ));
    }
    // `order` and `missing_bucket` belong to the source, not to its aggregation.
    let mut descending = false;
    let mut kept = Vec::new();
    for field in typed.value.fields().ok_or_else(invalid)? {
        match (field.name.as_str(), &field.value.kind) {
            ("order", Kind::String(order)) if order == "asc" || order == "desc" => {
                descending = order == "desc";
            }
            ("missing_bucket", Kind::Bool(_)) | ("missing_order", Kind::String(_)) => {}
            (name, _) if !takes(kind_name, name) => {
                let cause = body::unknown(kind_name, field);
                return Err(body::invalid_in("composite", sources, field, cause));
            }
            _ => kept.push(field.clone()),
        }
    }
    let node = Node {
        kind: Kind::Object(kept),
        ..typed.value.clone()
    };
    let read = |node: &Node| body::body(kind_name, &entry.name, node);
    let (mut kind, source) = read(&node).map_err(|cause| {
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
            *size = SOURCE_BUCKETS;
            *min_doc_count = 1;
            *order = vec![Order::Key { ascending: true }];
        }
        AggKind::Histogram { frame, .. } | AggKind::DateHistogram { frame, .. } => {
            frame.min_doc_count = 1;
        }
        _ => {}
    }
    Ok(SourceSpec {
        name: entry.name.clone(),
        kind,
        source,
        descending,
    })
}

/// Whether a source of the type `kind` has the parameter `name`, besides those above.
fn takes(kind: &str, name: &str) -> bool {
    match name {
        "field" | "order" | "missing_bucket" | "missing_order" => true,
        "interval" => kind != "terms",
        "format" | "calendar_interval" | "fixed_interval" | "offset" | "time_zone" => {
            kind == "date_histogram"
        }
        _ => false,
    }
}

/// Replaces each `composite` of `aggs`, at any depth, with itself, childless, and the chain of its sources beside it.
#[must_use]
pub fn expand(aggs: Vec<Agg>) -> Vec<Agg> {
    let mut out = Vec::with_capacity(aggs.len());
    for mut agg in aggs {
        agg.subs = expand(agg.subs);
        let AggKind::Composite(composite) = &agg.kind else {
            out.push(agg);
            continue;
        };
        let mut subs = std::mem::take(&mut agg.subs);
        for (depth, spec) in composite.sources.iter().enumerate().rev() {
            let name = if depth == 0 {
                chain_of(&agg.name)
            } else {
                CHAIN.to_owned()
            };
            subs = vec![Agg {
                name,
                kind: spec.kind.clone(),
                source: spec.source.clone(),
                subs,
                meta: None,
            }];
        }
        out.push(agg);
        out.extend(subs);
    }
    out
}

/// Refuses a `composite` that asks for a page of more than `search.max_buckets` buckets, as OpenSearch does before it
/// reads anything.
///
/// # Errors
///
/// OpenSearch's `too_many_buckets_exception`.
pub fn check_size(aggs: &[Agg]) -> Result<(), IndexError> {
    let limit = super::max_buckets();
    for agg in aggs {
        if let AggKind::Composite(composite) = &agg.kind
            && composite.multi.is_none()
            && composite.size > limit
        {
            return Err(IndexError::too_many_buckets(limit, composite.size));
        }
        check_size(&agg.subs)?;
    }
    Ok(())
}

/// Whether `agg` is the top of a chain [`expand`] made.
#[must_use]
pub fn is_chain(agg: &Agg) -> bool {
    agg.name.ends_with(CHAIN)
}

/// The sub-aggregations of `agg`, one of `aggs`: a composite's are at the bottom of the chain beside it.
#[must_use]
pub fn subs_of<'a>(aggs: &'a [Agg], agg: &'a Agg) -> &'a [Agg] {
    if !matches!(agg.kind, AggKind::Composite(_)) {
        return &agg.subs;
    }
    let top = format!("{}{CHAIN}", agg.name);
    let mut link = aggs.iter().find(|other| other.name == top);
    while let Some(Agg { subs, .. }) = link {
        match subs.as_slice() {
            [next] if next.name == CHAIN => link = Some(next),
            _ => return subs,
        }
    }
    &[]
}

/// Refuses a `composite` inside any aggregation but `nested`, `reverse_nested` and `filter`; a `multi_terms` may be anywhere.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_parents(aggs: &[Agg]) -> Result<(), IndexError> {
    below(aggs, None)
}

/// [`check_parents`] below `barrier`, the nearest aggregation around `aggs` that takes no `composite`.
fn below(aggs: &[Agg], barrier: Option<&AggKind>) -> Result<(), IndexError> {
    for agg in aggs.iter().filter(|agg| !is_chain(agg)) {
        let own = match (&agg.kind, barrier) {
            (AggKind::Composite(composite), Some(parent)) if composite.multi.is_none() => {
                return Err(IndexError::illegal_argument(format!(
                    "[composite] aggregation cannot be used with a parent aggregation of type: [{}]",
                    class::factory(parent)
                )));
            }
            (AggKind::Nested(_) | AggKind::ReverseNested(_) | AggKind::Filter(_), barrier) => {
                barrier
            }
            (kind, _) => Some(kind),
        };
        below(subs_of(aggs, agg), own)?;
    }
    Ok(())
}

/// Whether a `composite` or `multi_terms` is among `aggs`, at any depth.
fn has(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| matches!(agg.kind, AggKind::Composite(_)) || has(&agg.subs))
}

/// Replaces, in `rendered`, the chain of each `composite` of `aggs` with the composite's buckets.
///
/// # Errors
///
/// `illegal_argument_exception` when `after` lacks a source's value.
pub fn collapse(aggs: &[Agg], rendered: &mut Map<String, Value>) -> Result<(), IndexError> {
    for agg in aggs {
        if !has(&agg.subs) {
            continue;
        }
        let Some(Value::Object(shown)) = rendered.get_mut(&agg.name) else {
            continue;
        };
        if agg.kind.is_single() {
            collapse(&agg.subs, shown)?;
            continue;
        }
        let buckets: Vec<&mut Value> = match shown.get_mut("buckets") {
            Some(Value::Array(buckets)) => buckets.iter_mut().collect(),
            Some(Value::Object(buckets)) => buckets.values_mut().collect(),
            _ => Vec::new(),
        };
        for bucket in buckets.into_iter().filter_map(Value::as_object_mut) {
            collapse(&agg.subs, bucket)?;
        }
    }
    for agg in aggs {
        let AggKind::Composite(composite) = &agg.kind else {
            continue;
        };
        let other = page::other(rendered.get(&agg.name));
        let chain = rendered
            .remove(&format!("{}{CHAIN}", agg.name))
            .unwrap_or(Value::Null);
        let mut rows = Vec::new();
        flatten(composite, &chain, 0, &mut Map::new(), &mut rows);
        if let Some(multi) = &composite.multi {
            let mut out = super::multi_terms::render(multi, composite.sources.len(), rows, other);
            if let Some(meta) = &agg.meta {
                out.insert("meta".into(), meta.clone());
            }
            rendered.insert(agg.name.clone(), Value::Object(out));
            continue;
        }
        rows.sort_by(|a, b| compare(composite, &a.0, &b.0));
        if let Some(after) = &composite.after {
            for spec in &composite.sources {
                if !after.contains_key(&spec.name) {
                    return Err(IndexError::illegal_argument(format!(
                        "Missing value for [after.{}]",
                        spec.name
                    )));
                }
            }
            rows.retain(|(key, _)| compare(composite, key, after) == Ordering::Greater);
        }
        rows.truncate(composite.size);
        let mut out = Map::new();
        if let Some((key, _)) = rows.last() {
            out.insert("after_key".into(), Value::Object(key.clone()));
        }
        let buckets = rows
            .into_iter()
            .map(|(key, mut bucket)| {
                bucket.insert("key".into(), Value::Object(key));
                Value::Object(bucket)
            })
            .collect();
        out.insert("buckets".into(), Value::Array(buckets));
        if let Some(meta) = &agg.meta {
            out.insert("meta".into(), meta.clone());
        }
        rendered.insert(agg.name.clone(), Value::Object(out));
    }
    Ok(())
}

/// A composite bucket: its key, and the rest of the bucket (`doc_count` and the sub-aggregations).
type Row = (Map<String, Value>, Map<String, Value>);

/// The rows below `node`, the result of source `depth` of the chain: each bottom bucket with its composite key.
fn flatten(
    composite: &Composite,
    node: &Value,
    depth: usize,
    key: &mut Map<String, Value>,
    rows: &mut Vec<Row>,
) {
    let Some(spec) = composite.sources.get(depth) else {
        return;
    };
    let Some(buckets) = node.get("buckets").and_then(Value::as_array) else {
        return;
    };
    for bucket in buckets {
        let Value::Object(bucket) = bucket else {
            continue;
        };
        if breaker::tripped() {
            // Past the memory searches may use: the search fails once this returns.
            return;
        }
        let text;
        // A date shows as text only when the source gives a `format`, else as epoch milliseconds; `multi_terms`
        // shows every value as its `terms` bucket shows it as text, when it does.
        let shown = match (&spec.kind, &spec.source.format) {
            (AggKind::DateHistogram { .. }, Some(_)) => bucket.get("key_as_string"),
            (AggKind::Terms { .. }, _) if composite.multi.is_some() => {
                bucket.get("key_as_string").or_else(|| bucket.get("key"))
            }
            (AggKind::Terms { .. }, _) if is_boolean(bucket.get("key_as_string")) => {
                text = Value::Bool(bucket["key_as_string"] == "true");
                Some(&text)
            }
            _ => bucket.get("key"),
        };
        key.insert(spec.name.clone(), shown.cloned().unwrap_or(Value::Null));
        if depth + 1 < composite.sources.len() {
            flatten(
                composite,
                bucket.get(CHAIN).unwrap_or(&Value::Null),
                depth + 1,
                key,
                rows,
            );
        } else {
            let mut out = bucket.clone();
            out.remove("key");
            out.remove("key_as_string");
            breaker::grew(breaker::bucket(key) + breaker::size_of_map(&out));
            rows.push((key.clone(), out));
        }
    }
    key.remove(&spec.name);
}

/// Whether `text`, the key of a `terms` bucket as text, is that of a boolean, which `composite` shows as one.
fn is_boolean(text: Option<&Value>) -> bool {
    matches!(text.and_then(Value::as_str), Some("true" | "false"))
}

/// Orders two composite keys by each source's values in turn, each in its own direction.
fn compare(composite: &Composite, a: &Map<String, Value>, b: &Map<String, Value>) -> Ordering {
    for spec in &composite.sources {
        let order = value_order(a.get(&spec.name), b.get(&spec.name));
        let order = if spec.descending {
            order.reverse()
        } else {
            order
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// Numbers numerically, text by its bytes, a missing value first.
#[must_use]
pub fn value_order(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    match (a, b) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            Num::of_json(a).compare(Num::of_json(b))
        }
        (Some(Value::String(a)), Some(Value::String(b))) => a.as_bytes().cmp(b.as_bytes()),
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a.cmp(b),
        (None | Some(Value::Null), None | Some(Value::Null)) => Ordering::Equal,
        (None | Some(Value::Null), _) => Ordering::Less,
        (_, None | Some(Value::Null)) => Ordering::Greater,
        (Some(a), Some(b)) => a.to_string().cmp(&b.to_string()),
    }
}

pub mod page;

#[cfg(test)]
mod tests;
