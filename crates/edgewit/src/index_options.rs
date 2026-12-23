//! The index options of a request, `ignore_unavailable`, `allow_no_indices` and `expand_wildcards`, and the indices
//! that a request for index metadata reads with them.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    catalog::{Catalog, IndexMeta, as_sent},
    error::IndexError,
    restrict,
    settings::Level,
};

use crate::{error::OpenSearchError, indices::blocking, params, security::restrictions::Reader};

/// The parameters of a request for index metadata. `local` changes nothing: a node always answers from its own copy
/// of the metadata.
pub(crate) const PARAMS: &[&str] = &[
    "ignore_unavailable",
    "allow_no_indices",
    params::EXPAND_WILDCARDS,
    "local",
];

/// The comma-separated `expr` without the concrete names that name nothing, when `ignore_unavailable` is set;
/// `None` when nothing is left, so the request matches no index.
///
/// # Errors
///
/// A 400 for a non-boolean index option, and with `allow_no_indices=false`
/// a 404 for a wildcard that matches no index.
pub(crate) fn available(
    catalog: &Catalog,
    query: &[(String, String)],
    expr: &str,
) -> Result<Option<String>, OpenSearchError> {
    let allow_no_indices = flag(query, "allow_no_indices")?.unwrap_or(true);
    let ignore_unavailable = flag(query, "ignore_unavailable")?.unwrap_or(false);
    if !allow_no_indices
        && let Some(empty) = expr.split(',').find(|part| {
            part.contains('*') && catalog.resolve(part).is_ok_and(|names| names.is_empty())
        })
    {
        return Err(IndexError::not_found(&as_sent(empty)).into());
    }
    if !ignore_unavailable {
        return Ok(Some(expr.to_owned()));
    }
    let kept: Vec<&str> = expr
        .split(',')
        .filter(|part| part.contains('*') || part.starts_with('-') || catalog.resolve(part).is_ok())
        .collect();
    Ok((!kept.is_empty()).then(|| kept.join(",")))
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

/// The indices `expr` names whose metadata may be read, without the fields that `reader`'s roles hide.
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
    let Some(expr) = available(&catalog, query, expr)? else {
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
