//! Whether a query can be saved in a `percolator` field.

use std::sync::LazyLock;

use serde_json::Value;
use tantivy::Searcher;

use crate::{
    error::IndexError,
    json_tree,
    mapping::Mappings,
    search::{
        self, aliased,
        compile::{self, Place},
        query::{self, Query},
        related::Side,
        template_query, uncreated, unmapped,
    },
    store::{SchemaFields, memory},
};

/// An index without documents, for the errors of a query.
static NOTHING: LazyLock<Option<(Searcher, SchemaFields)>> = LazyLock::new(memory::nothing);

/// Checks that `value`, which a document has in a `percolator` field, is a query that runs on the index `on` with
/// `mappings`, which have all its fields.
///
/// # Errors
///
/// OpenSearch's for anything else, and for a query on parents or children.
pub fn check(on: &Place<'_>, mappings: &Mappings, value: &Value) -> Result<(), IndexError> {
    if template_query::is_part_of(value) {
        return Err(template_query::too_late());
    }
    let node = json_tree::parse(&value.to_string()).map_err(IndexError::mapper_parsing)?;
    let query = query::parse(&node)?;
    if let Some(name) = joined(&query) {
        return Err(IndexError::illegal_argument(format!(
            "the [{name}] query is unsupported inside a percolator query"
        )));
    }
    let Some((searcher, schema)) = &*NOTHING else {
        return Ok(());
    };
    let taken = mappings.for_saved();
    let ctx = &on.context(
        taken.as_ref().unwrap_or(mappings),
        (searcher, *schema),
        search::now(),
    );
    if taken.is_none()
        && let Some(field) = unmapped::first(&query, mappings)
    {
        return Err(unmapped::refused(ctx, &field));
    }
    let query = aliased::query(&query, ctx.mappings, Some(ctx.names));
    compile::compile(&query, ctx)
        .map(drop)
        .map_err(uncreated::bare)
}

/// The name of the first query on parents or children that `query` asks, where OpenSearch looks for one.
fn joined(query: &Query) -> Option<&'static str> {
    match query {
        Query::Related(related) => Some(match related.side {
            Side::Children { .. } => "has_child",
            _ => "has_parent",
        }),
        _ => unmapped::parts(query).into_iter().find_map(joined),
    }
}
