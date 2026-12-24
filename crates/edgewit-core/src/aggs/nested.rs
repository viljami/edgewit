//! `nested` and `reverse_nested` in a request (ADR 0117): from documents to the objects of a `nested` field, and back.
//! [`super::objects`] runs them.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/nested/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/reverse-nested/>

use super::{
    measure::{self, parts},
    request::{Agg, AggKind},
    state::State,
    top_hits,
    values::to_f64,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    json_tree::{Kind, Node},
    mapping::{FieldType, Mappings},
    search::nested::is_under,
};

/// The aggregation of type `kind` called `name` with the body `node`, or `None` when it is neither of the two.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a `nested` without a `path`.
pub fn parse(kind: &str, name: &str, node: &Node) -> Result<Option<AggKind>, IndexError> {
    if !matches!(kind, "nested" | "reverse_nested") {
        return Ok(None);
    }
    let path = only_text(kind, name, node, "path")?;
    if kind == "reverse_nested" {
        return Ok(Some(AggKind::ReverseNested(path)));
    }
    let path = path.ok_or_else(|| {
        IndexError::parsing(
            format!("Missing [path] field for nested aggregation [{name}]"),
            node.end,
        )
    })?;
    Ok(Some(AggKind::Nested(path)))
}

/// The text at `key`, the only parameter that the aggregation of type `kind` called `name` takes.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for any other.
pub(super) fn only_text(
    kind: &str,
    name: &str,
    node: &Node,
    key: &str,
) -> Result<Option<String>, IndexError> {
    let Some(fields) = node.fields() else {
        return Err(IndexError::parsing(
            format!(
                "Expected [START_OBJECT] under [{kind}], but got a [{}] in [{name}]",
                node.token()
            ),
            node.pos,
        ));
    };
    let mut text = None;
    for field in fields {
        match (field.name.as_str(), &field.value.kind) {
            (given, Kind::String(value)) if given == key => text = Some(value.clone()),
            (unknown, Kind::String(_)) => {
                return Err(IndexError::parsing(
                    format!("Unknown key for a VALUE_STRING in [{name}]: [{unknown}]."),
                    field.value.pos,
                ));
            }
            _ => {
                return Err(IndexError::parsing(
                    format!("Unexpected token {} in [{name}].", field.value.token()),
                    field.value.pos,
                ));
            }
        }
    }
    Ok(text)
}

/// Refuses aggregations that run as searches of a bucket's documents inside one whose documents are objects
/// or that no query finds again.
///
/// # Errors
///
/// Edgewit's `illegal_argument_exception`.
pub fn check_subs(kind: &AggKind, subs: &[Agg]) -> Result<(), IndexError> {
    if is_nested(kind)
        && let Some(name) = background_in(subs)
    {
        return Err(IndexError::illegal_argument(format!(
            "[{name}] under [{}] is not supported by Edgewit",
            kind.name()
        )));
    }
    if (is_nested(kind) || matches!(kind, AggKind::Sampler(_) | AggKind::Varied(_)))
        && top_hits::has_deferred(subs)
    {
        return Err(IndexError::illegal_argument(format!(
            "[top_hits] under [{}] is not supported by Edgewit",
            kind.name()
        )));
    }
    Ok(())
}

/// The type of one of `aggs`, at any depth, that compares the documents of its bucket with others of the index or with
/// each other.
fn background_in(aggs: &[Agg]) -> Option<&'static str> {
    aggs.iter().find_map(|agg| match &agg.kind {
        AggKind::Significant(_) | AggKind::Sampler(_) => Some(agg.kind.name()),
        _ => background_in(&agg.subs),
    })
}

/// Whether the documents of the bucket are others than those the aggregation gets.
#[must_use]
pub fn is_nested(kind: &AggKind) -> bool {
    matches!(kind, AggKind::Nested(_) | AggKind::ReverseNested(_))
}

/// Whether the aggregations inside collect documents of their own, not those of the block that the one of `kind` gets.
#[must_use]
pub fn is_apart(kind: &AggKind) -> bool {
    is_nested(kind) || matches!(kind, AggKind::Sampler(_) | AggKind::Joined(_))
}

/// Whether any of `aggs`, at any depth, reads objects.
#[must_use]
pub fn is_in(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| is_nested(&agg.kind) || is_in(&agg.subs))
}

/// Whether a `reverse_nested` is among `aggs`, at any depth.
#[must_use]
pub fn has_reverse(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| matches!(agg.kind, AggKind::ReverseNested(_)) || has_reverse(&agg.subs))
}

/// Where `agg`, one that runs on the objects at `scope`, leads: the path of the objects, empty for the documents, or
/// `None` when the index has no such field; and the scope its sub-aggregations are resolved in.
///
/// # Errors
///
/// OpenSearch's for a path that is no `nested` field and a `reverse_nested` outside a `nested`; Edgewit's for a path
/// that leads the wrong way.
pub fn target<'a>(
    agg: &'a Agg,
    mappings: &Mappings,
    scope: &'a str,
) -> Result<(Option<String>, &'a str), IndexError> {
    let path = match &agg.kind {
        AggKind::ReverseNested(_) if scope.is_empty() => {
            return Err(IndexError::illegal_argument(format!(
                "Reverse nested aggregation [{}] can only be used inside a [nested] aggregation",
                agg.name
            )));
        }
        AggKind::ReverseNested(None) => return Ok((Some(String::new()), "")),
        AggKind::Nested(path) | AggKind::ReverseNested(Some(path)) => path,
        _ => return Ok((None, scope)),
    };
    let kind = agg.kind.name();
    if !matches!(fields::lookup(mappings, path), Some(FieldType::Object(_))) {
        return Ok((None, path));
    }
    if !mappings.is_nested(path) {
        return Err(IndexError::of(
            ErrorKind::AggregationExecutionException,
            format!("[{kind}] nested path [{path}] is not nested"),
        ));
    }
    let leads = match &agg.kind {
        AggKind::Nested(_) => is_under(path, scope),
        _ => path == scope || is_under(scope, path),
    };
    if !leads {
        return Err(IndexError::illegal_argument(format!(
            "[{kind}] path [{path}] does not lead from the objects at [{scope}]"
        )));
    }
    Ok((Some(path.clone()), path))
}

/// What `path` names in a bucket of an aggregation of `aggs` that has one ([`AggKind::is_single`]), or in the bucket of
/// a `filters` that `name['key']` names: `name`, `name.doc_count` or `name>_count` for its documents, or `name>` and a
/// path inside it. `None` for a path of another aggregation.
#[must_use]
pub fn value(aggs: &[Agg], states: &[State], path: &str) -> Option<f64> {
    let (step, rest) = path.split_once('>').unwrap_or((path, "_count"));
    let place = aggs.iter().position(|agg| agg.name == step);
    let place = place.or_else(|| {
        let (name, _) = parts(step);
        aggs.iter().position(|agg| agg.name == name)
    })?;
    let State::Ranges(buckets) = &states[place] else {
        return None;
    };
    let bucket = buckets.first().filter(|_| aggs[place].kind.is_single())?;
    Some(if rest == "_count" {
        to_f64(i64::try_from(bucket.count).unwrap_or(i64::MAX))
    } else {
        measure::value(&aggs[place].subs, &bucket.subs, rest)
    })
}
