//! How large one query may be, as OpenSearch 3 limits it: the clauses of one `bool`
//! (`indices.query.bool.max_clause_count`, 1024), the values of one `terms` query (`index.max_terms_count`, 65,536),
//! the length of a regular expression (`index.max_regex_length`, 1000) and the `nested` queries in each other
//! (`index.query.max_nested_depth`, 20).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use std::{
    fmt::Display,
    sync::atomic::{AtomicUsize, Ordering},
};

use super::{
    compile::Context,
    highlight::length,
    lucene_regex,
    nested::Nested,
    query::Query,
    request::{Paging, SearchRequest},
    term_pattern::{Kind, TermPattern},
    uncreated, unmapped,
};
use crate::{
    aggs::{Agg, request::AggKind},
    error::{ErrorKind, IndexError},
};

/// OpenSearch's `indices.query.bool.max_clause_count` default.
pub const MAX_CLAUSES: usize = 1024;

/// The node's `indices.query.bool.max_clause_count`, as `PUT _cluster/settings` last set it.
static CLAUSES: AtomicUsize = AtomicUsize::new(MAX_CLAUSES);

/// Sets this node's `indices.query.bool.max_clause_count`.
pub fn set_max_clauses(limit: usize) {
    CLAUSES.store(limit, Ordering::Relaxed);
}

/// How many clauses one `bool` may hold.
#[must_use]
pub fn max_clauses() -> usize {
    CLAUSES.load(Ordering::Relaxed)
}

/// Whether one `bool` may not hold `clauses` clauses.
#[must_use]
pub fn too_many(clauses: usize) -> bool {
    clauses > max_clauses()
}

/// Lucene's error for a query of too many clauses.
#[must_use]
pub fn too_many_clauses() -> IndexError {
    let why = format!("maxClauseCount is set to {}", max_clauses());
    IndexError::of(ErrorKind::TooManyClauses, why)
}

/// Refuses a `bool`, or a `match` of `clauses` words, that is too large.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` with Lucene's reason.
pub fn check_clauses(ctx: &Context<'_>, clauses: usize) -> Result<(), IndexError> {
    if too_many(clauses) {
        return Err(uncreated::by(ctx, too_many_clauses()));
    }
    Ok(())
}

/// Refuses a `bool` of `clauses` clauses, those of nested ones that Lucene takes in included.
///
/// # Errors
///
/// Lucene's `too_many_clauses`.
pub fn check_bool(clauses: usize) -> Result<(), IndexError> {
    let limit = max_clauses();
    if clauses > limit {
        return Err(IndexError::too_many_clauses(limit));
    }
    Ok(())
}

/// Refuses a query of `clauses` clauses in all its `bool`s. Lucene looks at the limit before it counts a clause, so it
/// takes one more than the limit.
///
/// # Errors
///
/// Lucene's `too_many_nested_clauses`.
pub fn check_tree(clauses: usize) -> Result<(), IndexError> {
    let limit = max_clauses();
    if clauses > limit.saturating_add(1) {
        return Err(IndexError::too_many_nested_clauses(limit));
    }
    Ok(())
}

/// Refuses a search that asks an index for more than its settings allow: hits (`max_result_window`) and
/// `docvalue_fields` (`max_docvalue_fields_search`), the same of each `top_hits`, and slices.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_windows(request: &SearchRequest, ctx: &Context<'_>) -> Result<(), IndexError> {
    let scrolls = request.paging == Paging::Scroll;
    let (window, limit) = (
        request.from.saturating_add(request.size),
        ctx.limits.result_window(),
    );
    let finds = request
        .suggest
        .as_ref()
        .is_none_or(|suggest| !suggest.alone);
    if window > limit && finds {
        if scrolls {
            return Err(batch_too_large(limit, window));
        }
        return Err(IndexError::illegal_argument(format!(
            "Result window is too large, from + size must be less than or equal to: [{limit}] but was [{window}]. See \
             the scroll api for a more efficient way to request large data sets. This limit can be set by changing \
             the [index.max_result_window] index level setting."
        )));
    }
    check_docvalue_fields(request, ctx)?;
    check_top_hits(request.aggs.as_deref().unwrap_or_default(), ctx)?;
    let Some(slices) = request.slice.as_ref().map(|slice| slice.max) else {
        return Ok(());
    };
    let limit = ctx.limits.slices(scrolls);
    if u64::try_from(slices).unwrap_or(0) <= limit {
        return Ok(());
    }
    let (kind, setting) = if scrolls {
        (ErrorKind::IllegalArgumentException, "max_slices_per_scroll")
    } else {
        (ErrorKind::RejectedExecutionException, "max_slices_per_pit")
    };
    Err(IndexError::of(
        kind,
        format!(
            "The number of slices [{slices}] is too large. It must be less than [{limit}]. This limit can be set by \
             changing the [index.{setting}] index level setting."
        ),
    ))
}

fn check_top_hits(aggs: &[Agg], ctx: &Context<'_>) -> Result<(), IndexError> {
    let limit = ctx.limits.inner_result_window();
    for agg in aggs {
        if let AggKind::TopHits(request) = &agg.kind {
            check_docvalue_fields(request, ctx)?;
            let window = request.from.saturating_add(request.size);
            if window > limit {
                let name = &agg.name;
                return Err(IndexError::illegal_argument(format!(
                    "Top hits result window is too large, the top hits aggregator [{name}]'s from + size must be less \
                     than or equal to: [{limit}] but was [{window}]. This limit can be set by changing the \
                     [index.max_inner_result_window] index level setting."
                )));
            }
        }
        check_top_hits(&agg.subs, ctx)?;
    }
    Ok(())
}

fn check_docvalue_fields(request: &SearchRequest, ctx: &Context<'_>) -> Result<(), IndexError> {
    if let Some(highlight) = &request.highlight {
        length::positive(highlight)?;
    }
    let (fields, limit) = (request.docvalue_fields.len(), ctx.limits.docvalue_fields());
    if fields > limit {
        return Err(IndexError::illegal_argument(format!(
            "Trying to retrieve too many docvalue_fields. Must be less than or equal to: [{limit}] but was [{fields}]. \
             This limit can be set by changing the [index.max_docvalue_fields_search] index level setting."
        )));
    }
    Ok(())
}

/// Refuses a `terms` query with more than the index's `max_terms_count` values.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`.
pub fn check_terms(ctx: &Context<'_>, values: usize) -> Result<(), IndexError> {
    let limit = ctx.limits.max_terms();
    if values > limit {
        return Err(uncreated::refused(
            ctx,
            format!(
                "The number of terms [{values}] used in the Terms Query request has \
                 exceeded the allowed maximum of [{limit}]. This maximum can be set by changing the \
                 [index.max_terms_count] index level setting."
            ),
        ));
    }
    Ok(())
}

/// Refuses a regular expression longer than the index's `max_regex_length`, before anything reads it. `used_in` is
/// where OpenSearch says it was: `Regexp Query request` or `[query_string]`.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`.
pub fn check_regex(ctx: &Context<'_>, regex: &str, used_in: &str) -> Result<(), IndexError> {
    let limit = ctx.limits.max_regex();
    // Java counts a character outside the basic plane, such as an emoji, as two.
    let length = regex.encode_utf16().count();
    if length > limit {
        return Err(uncreated::refused(
            ctx,
            format!(
                "The length of regex [{length}] used in the {used_in} has exceeded the allowed \
                 maximum of [{limit}]. This maximum can be set by changing the [index.max_regex_length] index level \
                 setting."
            ),
        ));
    }
    Ok(())
}

/// Refuses a `regexp` query whose pattern is too long ([`check_regex`]) or would need too large an automaton to
/// match, before any term is read. A query that is not a `regexp` passes. The automaton-size limit matches
/// OpenSearch's `index.max_determinized_states` default, so a short pattern with a huge bounded repetition such as
/// `a{2000000}` is refused with `too_complex_to_determinize_exception` instead of pinning a core.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for an over-long pattern, or `too_complex_to_determinize_exception`
/// for one whose automaton would be too large.
pub fn check_regexp(ctx: &Context<'_>, query: &TermPattern) -> Result<(), IndexError> {
    let Kind::Regexp(flags) = query.kind else {
        return Ok(());
    };
    check_regex(ctx, &query.value, "Regexp Query request")?;
    if let Ok(regex) = lucene_regex::Regex::new(&query.value, flags, query.case_insensitive)
        && regex.states() > lucene_regex::MAX_DETERMINIZED_STATES
    {
        return Err(IndexError::of(
            ErrorKind::TooComplexToDeterminizeException,
            format!(
                "Determinizing automaton would require more than {} states.",
                lucene_regex::MAX_DETERMINIZED_STATES
            ),
        ));
    }
    Ok(())
}

/// Refuses `query`, which is in `depth` others, with more `nested` queries in each other than the index's
/// `max_nested_depth`.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`.
pub fn check_depth(ctx: &Context<'_>, depth: usize, query: &Nested) -> Result<(), IndexError> {
    let limit = ctx.rules.nested_depth;
    if depth + 1 + deepest(&query.query) > limit {
        return Err(uncreated::refused(
            ctx,
            format!(
                "The depth of Nested Query is [{}] has exceeded the allowed maximum of [{limit}]. This maximum can be \
                 set by changing the [index.query.max_nested_depth] index level setting.",
                limit + 1
            ),
        ));
    }
    Ok(())
}

/// How many `nested` queries in `query` are in each other.
fn deepest(query: &Query) -> usize {
    if let Query::Nested(nested) = query {
        return 1 + deepest(&nested.query);
    }
    let parts = unmapped::parts(query).into_iter();
    parts.map(deepest).max().unwrap_or(0)
}

/// The refusal of a scroll, or of a bulk job, whose batches of `size` documents are over `limit`.
pub(crate) fn batch_too_large(limit: impl Display, size: impl Display) -> IndexError {
    IndexError::illegal_argument(format!(
        "Batch size is too large, size must be less than or equal to: [{limit}] but was [{size}]. Scroll batch sizes \
         cost as much memory as result windows so they are controlled by the [index.max_result_window] index level \
         setting."
    ))
}
