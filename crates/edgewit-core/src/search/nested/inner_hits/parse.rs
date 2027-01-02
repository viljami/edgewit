//! `inner_hits` as a request gives them.

use super::InnerHits;
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    search::{fetch_fields, params, request},
    suggest,
};

const NAME: &str = "inner_hits";
/// OpenSearch's default `size` for inner hits.
const DEFAULT_SIZE: i64 = 3;
/// The keys of a search body that inner hits take.
const KEYS: &[&str] = &[
    "from",
    "size",
    "sort",
    "_source",
    "stored_fields",
    "script_fields",
    "highlight",
    "track_scores",
];
/// Those that are true or false.
const FLAGS: &[&str] = &["version", "seq_no_primary_term", "explain"];
/// The key of [`InnerHits::of_bucket`].
pub const UNLIMITED: &str = "_unlimited";

/// Parses `inner_hits`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key or a value of the wrong kind, and those of a search body for
/// the others.
pub fn parse(node: &Node) -> Result<InnerHits, IndexError> {
    let mut name = None;
    let mut is_unlimited = false;
    let mut body = Vec::new();
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "name" => name = field.value.as_str().map(str::to_owned),
            // The query's own parameter decides.
            "ignore_unmapped" => {}
            // As in OpenSearch, it changes nothing here.
            "collapse" => collapse(field)?,
            // Edgewit's own, between the nodes of a cluster.
            UNLIMITED => is_unlimited = matches!(&field.value.kind, Kind::Bool(true)),
            "fields" | "docvalue_fields" => body.push(fetch_fields::of_object(field)?),
            key if FLAGS.contains(&key) => {
                let mut flag = field.clone();
                flag.value.kind = Kind::Bool(params::flag(NAME, field)?);
                body.push(flag);
            }
            key if KEYS.contains(&key) => body.push(field.clone()),
            _ => {
                return Err(suggest::unknown_field(NAME, field));
            }
        }
    }
    let size = body.iter().all(|field| field.name != "size");
    let body = Node {
        kind: Kind::Object(body),
        ..node.clone()
    };
    Ok(InnerHits {
        name,
        request: request::search(Some(&body), None, size.then_some(DEFAULT_SIZE))?,
        is_unlimited,
    })
}

/// Checks a `collapse`, which has a `field` and nothing else.
fn collapse(param: &Field) -> Result<(), IndexError> {
    let invalid = |pos: Pos| {
        let cause = IndexError::parsing("Invalid token in the inner collapse", pos);
        let what = "failed to parse field [collapse]";
        Err(IndexError::x_content(pos, NAME, what, Some(cause)))
    };
    let Kind::Object(fields) = &param.value.kind else {
        return Err(params::refused(NAME, param));
    };
    match fields.as_slice() {
        [] => invalid(param.value.end),
        [field, ..] if field.name != "field" => invalid(field.pos),
        [field, ..] if !matches!(field.value.kind, Kind::String(_)) => invalid(field.value.pos),
        [_, other, ..] => invalid(other.pos),
        [_] => Ok(()),
    }
}
