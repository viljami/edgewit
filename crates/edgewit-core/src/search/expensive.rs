//! The queries that `search.allow_expensive_queries: false` refuses (ADR 0265): those that read every word of a field, join
//! documents or run a script.
//! <https://docs.opensearch.org/3.10/query-dsl/#expensive-queries>

use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    compile::Context,
    fuzzy::Fuzzy,
    limits,
    query::Query,
    runs,
    term_pattern::{self, Kind, TermPattern},
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::FieldType,
};

/// The node's `search.allow_expensive_queries`, as `PUT _cluster/settings` last set it.
static ALLOWED: AtomicBool = AtomicBool::new(true);

/// Sets this node's `search.allow_expensive_queries`.
pub fn set_allowed(allowed: bool) {
    ALLOWED.store(allowed, Ordering::Relaxed);
}

/// The node's `search.derived_field.enabled`.
static DERIVED: AtomicBool = AtomicBool::new(true);

/// Sets this node's `search.derived_field.enabled`.
pub fn set_derived(allowed: bool) {
    DERIVED.store(allowed, Ordering::Relaxed);
}

/// Whether this node runs the scripts of derived fields.
#[must_use]
pub fn derived_are_allowed() -> bool {
    DERIVED.load(Ordering::Relaxed)
}

/// Whether this node runs expensive queries.
#[must_use]
pub fn are_allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

/// Refuses `query` when it is expensive and `ctx` allows none. Its clauses are looked at when they are compiled.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` that names the setting.
pub fn check(ctx: &Context<'_>, query: &Query) -> Result<(), IndexError> {
    if ctx.allows_expensive {
        return Ok(());
    }
    let what = match query {
        Query::Nested(_) | Query::Related(_) | Query::ParentId(_) => "[joining] queries",
        Query::Percolate(_) => "[percolate] queries",
        Query::Script(_) => "[script] queries",
        Query::ScriptScore(_) => "[script score] queries",
        Query::TermPattern(query) => match pattern(ctx, query)? {
            Some(what) => what,
            None => return Ok(()),
        },
        Query::Range(range) if !range.is_unbounded() && reads_words(ctx, &range.field) => {
            "[range] queries on [text] or [keyword] fields"
        }
        Query::Fuzzy(query) if !query.lenient && reads_any(ctx, query) => "[fuzzy] queries",
        _ => return Ok(()),
    };
    Err(refused(ctx, what))
}

/// What `query` is called when it reads every word of its field.
fn pattern(ctx: &Context<'_>, query: &TermPattern) -> Result<Option<&'static str>, IndexError> {
    if !reads_words(ctx, &query.field) {
        return Ok(None);
    }
    Ok(match query.kind {
        Kind::Term => None,
        Kind::Prefix => {
            let is_a_word = runs::starting(ctx.mappings, query).is_some()
                || term_pattern::starts::path(ctx, query).is_some();
            (!is_a_word).then_some("[prefix] queries")
        }
        Kind::Wildcard => Some("[wildcard] queries"),
        Kind::Regexp(_) => {
            limits::check_regex(ctx, &query.value, "Regexp Query request")?;
            Some("[regexp] queries")
        }
    })
}

fn reads_any(ctx: &Context<'_>, query: &Fuzzy) -> bool {
    query.fields.iter().any(|(path, _)| reads_words(ctx, path))
}

/// Whether a pattern on the field at `path` reads its words one by one. A `wildcard` has an index for patterns, and a
/// `constant_keyword` has one word.
#[must_use]
pub fn reads_words(ctx: &Context<'_>, path: &str) -> bool {
    let Some(field @ (FieldType::Keyword | FieldType::Text(_))) =
        fields::lookup(ctx.mappings, path)
    else {
        return false;
    };
    !ctx.mappings.is_wildcard(path) && ctx.mappings.constant(field, path).is_none()
}

fn refused(ctx: &Context<'_>, what: &str) -> IndexError {
    let hint = if what == "[prefix] queries" {
        " For optimised prefix queries on text fields please enable [index_prefixes]."
    } else {
        ""
    };
    let reason = format!(
        "{what} cannot be executed when 'search.allow_expensive_queries' is set to false.{hint}"
    );
    let cause = IndexError::of(ErrorKind::Exception, reason.clone());
    uncreated::by(ctx, cause)
}

#[cfg(test)]
mod tests;
