//! A query whose `rewrite` OpenSearch reads only when it asks a shard, where it fails (ADR 0252).

use tantivy::query::EmptyQuery;

use super::{
    compile::{Compiled, Context, shard_error},
    query::Query,
};
use crate::{error::IndexError, fields};

/// A query that fails on every shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The field it is on, without which it finds nothing; `None` when it fails on any index.
    pub field: Option<String>,
    pub reason: String,
}

impl Refused {
    /// As a query on `field`, or on any.
    #[must_use]
    pub fn query(field: Option<&str>, reason: String) -> Query {
        Query::Refused(Self {
            field: field.map(str::to_owned),
            reason,
        })
    }
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`, on an index that has the field.
pub fn compile(ctx: &Context<'_>, query: &Refused) -> Result<Compiled, IndexError> {
    let is_known = query.field.as_ref().is_none_or(|field| {
        fields::lookup(ctx.mappings, field).is_some() || fields::metadata(field).is_some()
    });
    if is_known {
        let reason = &query.reason;
        return Err(shard_error(
            ctx,
            format!("failed to create query: {reason}"),
        ));
    }
    Ok(Box::new(EmptyQuery))
}
