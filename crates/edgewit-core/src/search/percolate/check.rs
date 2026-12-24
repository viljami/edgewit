//! Whether a query can be saved in a `percolator` field.

use std::sync::LazyLock;

use serde_json::Value;
use tantivy::Searcher;

use crate::{
    error::{ErrorKind, IndexError},
    fields, json_tree,
    mapping::Mappings,
    search::{
        self, aliased,
        compile::{self, Place, shard_error},
        nested::candidates,
        query::{self, Query},
        query_string,
        related::Side,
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
    let ctx = &on.context(mappings, (searcher, *schema), search::now());
    if let Some(field) = unmapped(&query, mappings) {
        return Err(shard_error(
            ctx,
            format!("No field mapping can be found for the field with name [{field}]"),
        ));
    }
    let query = aliased::query(&query, mappings, Some(ctx.names));
    compile::compile(&query, ctx).map(drop).map_err(bare)
}

/// `why` as OpenSearch gives it for a query that no search asks: without `failed to create query`.
fn bare(why: IndexError) -> IndexError {
    match why.reason.strip_prefix("failed to create query: ") {
        Some(reason) if reason.starts_with("For input string") => {
            IndexError::of(ErrorKind::NumberFormatException, reason)
        }
        Some(reason) => IndexError::illegal_argument(reason),
        None => why,
    }
}

/// The name of the first query on parents or children that `query` asks, where OpenSearch looks for one.
fn joined(query: &Query) -> Option<&'static str> {
    match query {
        Query::Related(related) => Some(match related.side {
            Side::Children { .. } => "has_child",
            _ => "has_parent",
        }),
        _ => inner(query).into_iter().find_map(joined),
    }
}

/// The queries that `query` combines.
fn inner(query: &Query) -> Vec<&Query> {
    match query {
        Query::Bool(bool) => [&bool.filter, &bool.must, &bool.must_not, &bool.should]
            .into_iter()
            .flatten()
            .collect(),
        Query::DisMax { queries, .. } => queries.iter().collect(),
        Query::ConstantScore { filter, .. } => vec![filter],
        Query::FunctionScore(query) => query.queries().collect(),
        Query::Boosting(query) => vec![&query.negative, &query.positive],
        _ => Vec::new(),
    }
}

/// The first field that `query` names and `mappings` do not have.
fn unmapped(query: &Query, mappings: &Mappings) -> Option<String> {
    let is_mapped =
        |field: &str| fields::is_metadata(field) || fields::lookup(mappings, field).is_some();
    let parts = inner(query);
    let found = match query {
        Query::Nested(nested) => return unmapped(&nested.query, mappings),
        Query::ScriptScore(script) => return unmapped(&script.query, mappings),
        Query::QueryString(query) => {
            return query_string::outline(mappings, query)
                .and_then(|query| unmapped(&query, mappings));
        }
        Query::Fuzzy(query) => query
            .fields
            .iter()
            .map(|(field, _)| field.as_str())
            .collect(),
        Query::FunctionScore(query) => query.fields().collect(),
        _ if parts.is_empty() => candidates::reads(query).unwrap_or_default(),
        _ => Vec::new(),
    };
    let own = found.into_iter().find(|field| !is_mapped(field));
    let own = own.map(str::to_owned);
    own.or_else(|| {
        parts
            .into_iter()
            .find_map(|query| unmapped(query, mappings))
    })
}
