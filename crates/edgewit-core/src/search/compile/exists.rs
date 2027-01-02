//! The `exists` query (spec §3).

use tantivy::query::{AllQuery, BooleanQuery, EmptyQuery, Occur};

use super::{Compiled, Context, access::is_searchable, constant};
use crate::search::{
    column::{ColumnQuery, Test},
    multi_match::expand,
    source::glob,
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings, Properties, typing::Typed},
    search::uncreated,
    store::{FIELDS, NORMS},
};

/// The `exists` query on `path`.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a `rank_features` field, which only the names in it are asked for.
pub fn query(ctx: &Context<'_>, path: &str, boost: f32) -> Result<Compiled, IndexError> {
    // The documents show which have a masked value.
    let ctx = &Context {
        mappings: ctx.mappings.shown(),
        ..*ctx
    };
    if let Some(field @ (FieldType::RankFeatures | FieldType::SparseVector)) =
        fields::lookup(ctx.mappings, path)
    {
        let why = format!("[{}] fields do not support [exists] queries", field.name());
        return Err(uncreated::refused(ctx, why));
    }
    if let Some(parts) = ctx.mappings.typed_parts(path) {
        match parts.on {
            Typed::Whole(_) => {}
            // Every value has a length, though it may be too short for a run.
            Typed::Runs(_) if ctx.mappings.has_norms(path) => {
                return Ok(exists(ctx, parts.whole(), boost));
            }
            Typed::Runs(_) => return Ok(Box::new(EmptyQuery)),
            Typed::Starts(_) => {
                return Err(uncreated::refused(ctx, "null".to_owned()));
            }
        }
    }
    Ok(exists(ctx, path, boost))
}

/// Documents with a value of the field at `path`, of a field in the object there, or of one that the pattern `path` matches.
#[must_use]
pub fn exists(ctx: &Context<'_>, path: &str, boost: f32) -> Compiled {
    if in_every_document(path) {
        return constant(Box::new(AllQuery), boost);
    }
    if !path.contains('*') && fields::mapped(ctx.mappings, path).is_none() {
        return Box::new(EmptyQuery);
    }
    any_of(ctx, leaves(ctx.mappings, path), boost)
}

/// The fields that `exists` on `path` looks for, each with its [`column_root`].
pub(in crate::search) fn leaves(mappings: &Mappings, path: &str) -> Vec<(String, &'static str)> {
    let mut leaves = Vec::new();
    if path.contains('*') {
        for (leaf, _) in expand(mappings, &[(path.to_owned(), 1.0)]) {
            if let Some(field) = fields::lookup(mappings, &leaf) {
                leaves.push((leaf, column_root(field)));
            }
        }
        return leaves;
    }
    match fields::lookup(mappings, path) {
        None => {}
        Some(FieldType::Object(properties)) => {
            collect_leaves(mappings, properties, path, &mut leaves);
        }
        Some(field) => leaves.push((mappings.target(path).into_owned(), column_root(field))),
    }
    leaves
}

/// Whether every document has the field at `path`, or one that this pattern matches.
pub(in crate::search) fn in_every_document(path: &str) -> bool {
    fields::IN_EVERY_DOCUMENT
        .iter()
        .any(|name| glob(path, name))
}

/// Documents with a value of one of `leaves`, each with its [`column_root`].
fn any_of(ctx: &Context<'_>, leaves: Vec<(String, &'static str)>, boost: f32) -> Compiled {
    let clauses: Vec<(Occur, Compiled)> = leaves
        .into_iter()
        .filter(|(leaf, _)| {
            fields::lookup(ctx.mappings, leaf)
                .is_some_and(|field| has_trace(ctx.mappings, leaf, field))
        })
        .map(|(leaf, root)| {
            let query: Compiled = Box::new(ColumnQuery {
                root,
                path: leaf,
                test: Test::Exists,
            });
            (Occur::Should, query)
        })
        .collect();
    constant(Box::new(BooleanQuery::new(clauses)), boost)
}

/// Whether the documents with a value of `field`, mapped at `path`, can be told: ranges by their doc values too, though
/// queries do not search those alone.
fn has_trace(mappings: &Mappings, path: &str, field: &FieldType) -> bool {
    let is_range = matches!(field, FieldType::Range(_));
    is_searchable(mappings, path, field) || is_range && mappings.has_doc_values(path)
}

fn collect_leaves(
    mappings: &Mappings,
    properties: &Properties,
    path: &str,
    out: &mut Vec<(String, &'static str)>,
) {
    for (name, field) in properties {
        let full = format!("{path}.{name}");
        if let FieldType::Object(inner) = field {
            collect_leaves(mappings, inner, &full, out);
        } else {
            let field = fields::lookup(mappings, &full).unwrap_or(field);
            out.push((mappings.target(&full).into_owned(), column_root(field)));
        }
    }
}

/// The JSON field whose columns show that a field has a value: `_norms` for `text` and vectors, `_fields` for the rest.
pub(super) fn column_root(field: &FieldType) -> &'static str {
    if matches!(field, FieldType::Text(_) | FieldType::Knn(_)) {
        NORMS
    } else {
        FIELDS
    }
}
