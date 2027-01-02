//! Queries that OpenSearch refuses only when it asks a shard: with a `rewrite` that is none (ADR 0252), or with parts that do
//! not go together (ADR 0284), and a `hybrid` in another query (ADR 0296).

use tantivy::query::EmptyQuery;

use super::{
    compile::{Compiled, Context, shard_error},
    query::Query,
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError, numbered},
    fields,
};

/// A query that fails on every shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The field it is on, without which it finds nothing; `None` when it fails on any index.
    pub field: Option<String>,
    pub why: Why,
}

/// Why a query is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Because of an argument, for the reason given.
    Argument(String),
    /// It is a `hybrid` in a place for none.
    Hybrid(&'static str),
    /// It is a question that no agent wrote a query for.
    Question,
    /// `query_string` has a `default_field` and `fields`.
    Fields,
    /// Places that are not on the map, by what is wrong with them.
    Places(Vec<String>),
}

impl Refused {
    /// As a query on `field`, or on any, that an argument is wrong of.
    #[must_use]
    pub fn query(field: Option<&str>, reason: String) -> Query {
        Query::Refused(Self {
            field: field.map(str::to_owned),
            why: Why::Argument(reason),
        })
    }

    /// As a query on any index.
    #[must_use]
    pub const fn because(why: Why) -> Query {
        Query::Refused(Self { field: None, why })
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
    if !is_known {
        return Ok(Box::new(EmptyQuery));
    }
    let invalid =
        |faults: &[String]| IndexError::of(ErrorKind::QueryValidationException, numbered(faults));
    Err(match &query.why {
        Why::Argument(reason) if reason.starts_with("For input string") => uncreated::by(
            ctx,
            IndexError::of(ErrorKind::NumberFormatException, reason),
        ),
        Why::Argument(reason) => uncreated::refused(ctx, reason),
        Why::Hybrid(reason) => IndexError::illegal_argument(*reason),
        Why::Question => super::agentic::unanswered(ctx),
        Why::Fields => {
            let why =
                "[query_string] cannot use [fields] parameter in conjunction with [default_field]";
            uncreated::by(ctx, invalid(&[why.to_owned()]))
        }
        Why::Places(faults) => shard_error(
            ctx,
            "couldn't validate latitude/ longitude values".to_owned(),
        )
        .with_caused_by(invalid(faults)),
    })
}
