//! The `exists` query (spec §3).

use tantivy::query::{BooleanQuery, EmptyQuery, Occur};

use super::{Compiled, Context, access::is_searchable, constant};
use crate::search::column::{ColumnQuery, Test};
use crate::{
    fields,
    mapping::{FieldType, Mappings, Properties},
    store::{FIELDS, NORMS},
};

/// Documents with a value of the field at `path`, or of a field in the object there.
#[must_use]
pub fn exists(ctx: &Context<'_>, path: &str, boost: f32) -> Compiled {
    let mut leaves = Vec::new();
    match fields::lookup(ctx.mappings, path) {
        None => return Box::new(EmptyQuery),
        Some(FieldType::Object(properties)) => {
            collect_leaves(ctx.mappings, properties, path, &mut leaves);
        }
        Some(field) => leaves.push((ctx.mappings.target(path).into_owned(), column_root(field))),
    }
    let clauses: Vec<(Occur, Compiled)> = leaves
        .into_iter()
        .filter(|(leaf, _)| {
            fields::lookup(ctx.mappings, leaf)
                .is_some_and(|field| is_searchable(ctx.mappings, leaf, field))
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

/// The JSON field whose columns show that a field has a value: `_norms` for `text`, `_fields` for the rest.
pub(super) fn column_root(field: &FieldType) -> &'static str {
    if matches!(field, FieldType::Text(_)) {
        NORMS
    } else {
        FIELDS
    }
}
