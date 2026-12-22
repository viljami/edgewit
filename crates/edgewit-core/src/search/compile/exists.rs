//! The `exists` query (spec §3).

use tantivy::query::{BooleanQuery, EmptyQuery, Occur};

use super::{Compiled, Context, access::is_searchable, constant};
use crate::search::column::{ColumnQuery, Test};
use crate::{
    fields,
    mapping::{FieldType, Properties},
    store::{FIELDS, NORMS},
};

/// Documents with a value of the field at `path`, or of a field in the object there.
#[must_use]
pub fn exists(ctx: &Context<'_>, path: &str, boost: f32) -> Compiled {
    let mut leaves = Vec::new();
    match fields::lookup(ctx.mappings, path) {
        None => return Box::new(EmptyQuery),
        Some(FieldType::Object(properties)) => collect_leaves(properties, path, &mut leaves),
        Some(field) => leaves.push((path.to_owned(), column_root(field))),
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

fn collect_leaves(properties: &Properties, path: &str, out: &mut Vec<(String, &'static str)>) {
    for (name, field) in properties {
        let full = format!("{path}.{name}");
        match field {
            FieldType::Object(inner) => collect_leaves(inner, &full, out),
            _ => out.push((full, column_root(field))),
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
