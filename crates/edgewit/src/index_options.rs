//! The index options of a request, `ignore_unavailable`, `allow_no_indices` and `expand_wildcards`, and the indices
//! that a request for index metadata reads with them.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    catalog::{Catalog, IndexMeta, States, as_sent, parts, refuse_stateless},
    error::IndexError,
    restrict,
    settings::Level,
};

use crate::{
    error::OpenSearchError, indices::blocking, params, security::restrictions::Reader,
    wildcards::open_by_default,
};

/// The parameters this module reads.
pub(crate) const OPTIONS: &[&str] = &[
    "ignore_throttled",
    "ignore_unavailable",
    "allow_no_indices",
    params::EXPAND_WILDCARDS,
];

/// The parameters of a request for index metadata. `local` changes nothing: a node always answers from its own copy
/// of the metadata.
pub(crate) const PARAMS: &[&str] = &[
    "ignore_throttled",
    "ignore_unavailable",
    "allow_no_indices",
    params::EXPAND_WILDCARDS,
    "local",
];

/// What `ignore_unavailable` does with the closed indices a request names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closed {
    /// They are there like any other: the request reads or changes metadata.
    Kept,
    /// They are as unavailable as a missing one: the request reads documents or shards.
    LeftOut,
}

/// The comma-separated `expr` without the names that `ignore_unavailable` leaves out; `None` when nothing is left.
///
/// # Errors
///
/// A 400 for a non-boolean index option, and with `allow_no_indices=false` a 404 for a wildcard that matches no index
/// and for an expression of which nothing is left.
pub(crate) fn available(
    catalog: &Catalog,
    query: &[(String, String)],
    expr: &str,
    closed: Closed,
) -> Result<Option<String>, OpenSearchError> {
    let allow_no_indices = flag(query, "allow_no_indices")?.unwrap_or(true);
    let ignore_unavailable = flag(query, "ignore_unavailable")?.unwrap_or(false);
    // No index is throttled, in OpenSearch neither.
    flag(query, "ignore_throttled")?;
    let reaches_none = |expr: &str| catalog.resolve(expr).is_ok_and(|names| names.is_empty());
    if !allow_no_indices {
        let mut globs = parts(expr).filter(|part| part.text.contains('*'));
        if let Some(empty) = globs.find(|part| reaches_none(part.text)) {
            return Err(IndexError::not_found(&as_sent(empty.text)).into());
        }
        if parts(expr).any(|part| part.excluded) && reaches_none(expr) {
            return Err(all_excluded().into());
        }
    }
    if !ignore_unavailable {
        return Ok(Some(expr.to_owned()));
    }
    let mut kept = catalog.known(expr);
    if closed == Closed::LeftOut {
        kept = kept.and_then(|expr| catalog.without_closed(&expr));
    }
    if kept.is_none() && !allow_no_indices {
        return Err(IndexError::not_found(&as_sent(expr)).into());
    }
    Ok(kept)
}

/// OpenSearch's error for an expression whose exclusions leave nothing: it names no index.
fn all_excluded() -> IndexError {
    IndexError {
        index: None,
        index_uuid: None,
        resource_type: None,
        ..IndexError::not_found("null")
    }
}

/// As [`available`], with an expression that reaches nothing when nothing is left.
///
/// # Errors
///
/// Those of [`available`].
pub(crate) fn available_or_none(
    catalog: &Catalog,
    query: &[(String, String)],
    expr: &str,
    closed: Closed,
) -> Result<String, OpenSearchError> {
    let kept = available(catalog, query, expr, closed)?;
    Ok(kept.unwrap_or_else(nothing))
}

/// As [`available`] for a request that needs an index to apply to, and takes closed ones.
///
/// # Errors
///
/// Those of [`available`], and a 404 when a wildcard reaches no state, or with `ignore_unavailable` no index is left.
pub(crate) fn needed(
    catalog: &Catalog,
    query: &[(String, String)],
    expr: &str,
) -> Result<String, OpenSearchError> {
    let missing = || IndexError::not_found(&as_sent(expr));
    let kept = available(catalog, query, expr, Closed::Kept)?.ok_or_else(missing)?;
    refuse_stateless(&kept)?;
    let ignoring = flag(query, "ignore_unavailable")? == Some(true);
    if ignoring && catalog.resolve(&kept)?.is_empty() {
        return Err(missing().into());
    }
    Ok(kept)
}

/// An expression that reaches no index.
pub(crate) fn nothing() -> String {
    States::NONE.mark("_all")
}

/// An index option's boolean, refused with OpenSearch's message for these options.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub(crate) fn flag(
    query: &[(String, String)],
    name: &str,
) -> Result<Option<bool>, OpenSearchError> {
    match params::last(query, name) {
        None => Ok(None),
        Some("" | "true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(OpenSearchError::illegal_argument(format!(
            "Could not convert [{name}] to boolean"
        ))),
    }
}

/// The indices `expr` names whose metadata may be read, without the fields that `reader`'s roles hide. A wildcard
/// reaches open indices when the request does not say which.
///
/// # Errors
///
/// Those of [`available`], of [`Catalog::resolve_for`] and of [`Reader::restrictions`], and a 400 for a `local` that
/// is not a boolean.
pub(crate) async fn metadata(
    catalog: Arc<Catalog>,
    reader: Reader,
    query: &[(String, String)],
    expr: &str,
) -> Result<Vec<IndexMeta>, Response> {
    params::boolean(query, "local")?;
    let expr = open_by_default(query, expr);
    let Some(expr) = available(&catalog, query, &expr, Closed::Kept)? else {
        return Ok(Vec::new());
    };
    let metas = blocking(move || {
        let names = catalog.resolve_for(&expr, Level::MetadataRead)?;
        let metas: Vec<IndexMeta> = names.iter().filter_map(|name| catalog.get(name)).collect();
        let restrictions = reader.restrictions(&metas)?;
        Ok(metas
            .into_iter()
            .map(|meta| restrict::restrict_meta(meta, &restrictions))
            .collect())
    })
    .await?;
    Ok(metas)
}
