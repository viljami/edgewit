//! The derived fields that a search brings itself.

use std::{borrow::Cow, sync::Arc};

use serde_json::Value;

use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    mapping::{Mappings, derived},
    search::{Target, expensive, request::SearchRequest},
};

/// `targets`, which know the fields that `request` defines.
///
/// # Errors
///
/// Those of [`on`].
pub fn to<'a>(
    targets: &'a [Target],
    request: &SearchRequest,
) -> Result<Cow<'a, [Target]>, IndexError> {
    if request.derived.is_none() && !targets.iter().any(|(meta, _)| is_off(meta)) {
        return Ok(Cow::Borrowed(targets));
    }
    let targets = targets.iter().map(|(meta, shard)| {
        let meta = on(meta, request).map_err(|why| why.on_shard(&meta.name))?;
        Ok((meta.into_owned(), Arc::clone(shard)))
    });
    targets.collect::<Result<_, _>>().map(Cow::Owned)
}

/// The index of `meta`, which knows the fields that `request` defines.
///
/// # Errors
///
/// Those of [`derived::parse`], and OpenSearch's for an index or a cluster that does not allow them.
pub fn on<'a>(
    meta: &'a IndexMeta,
    request: &SearchRequest,
) -> Result<Cow<'a, IndexMeta>, IndexError> {
    match &request.derived {
        Some(given) => with(meta, given).map(Cow::Owned),
        None if is_off(meta) => {
            let mut meta = meta.clone();
            each(&mut meta.mappings, |mappings| mappings.derived.clear());
            Ok(Cow::Owned(meta))
        }
        None => Ok(Cow::Borrowed(meta)),
    }
}

/// Whether the index has derived fields that nobody may read: they are as fields that it does not have.
fn is_off(meta: &IndexMeta) -> bool {
    !meta.mappings.derived.is_empty() && !are_on(meta)
}

fn are_on(meta: &IndexMeta) -> bool {
    meta.settings.allows_derived() && expensive::derived_are_allowed()
}

fn with(meta: &IndexMeta, given: &Value) -> Result<IndexMeta, IndexError> {
    allowed(meta)?;
    let mut read = derived::parse(given)?;
    for field in read.values_mut() {
        field.of_search = true;
    }
    let mut meta = meta.clone();
    each(&mut meta.mappings, |mappings| {
        mappings.derived.extend(read.clone());
    });
    Ok(meta)
}

/// Changes `mappings`, and those that tell a restricted user less.
fn each(mappings: &mut Mappings, change: impl Fn(&mut Mappings)) {
    change(mappings);
    let Some(restricted) = &mut mappings.restricted else {
        return;
    };
    change(Arc::make_mut(&mut restricted.all));
    let others = [&mut restricted.searched, &mut restricted.shown];
    for other in others.into_iter().flatten() {
        change(Arc::make_mut(other));
    }
}

fn allowed(meta: &IndexMeta) -> Result<(), IndexError> {
    let why = if !are_on(meta) {
        "'index.query.derived_field.enabled' or 'search.derived_field.enabled' is set to false."
    } else if !expensive::are_allowed() {
        "'search.allow_expensive_queries' is set to false."
    } else {
        return Ok(());
    };
    Err(IndexError::of(
        ErrorKind::Exception,
        format!("[derived field] queries cannot be executed when {why}"),
    ))
}
