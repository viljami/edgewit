//! Document- and field-level security and field masking (ADR 0040): what the `dls`, `fls` and `masked_fields` of a
//! user's roles leave of each index, and the requests that cannot honor them yet, which are refused rather than
//! answered in full.
//!
//! Searches (`_search`, `_msearch`, `_count`, `_cat/count`, scrolls), `GET /{index}/_doc/{id}`, `_mget` and
//! `_field_caps` and the change feed (ADR 0171) apply them. Updates are refused as OpenSearch refuses them. Every other request that reads documents
//! of a restricted index is refused with a 403 `security_exception`: `_reindex`, `_delete_by_query`,
//! `_update_by_query`, `_clone`, `_split`, `_shrink` and point in time searches. In a cluster every node applies them to its own shards, from the
//! user's identity the coordinating node sends ([`super::identity`]).

use std::sync::Arc;

use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
    restrict::{self, Mask, Masked, Restriction, Restrictions},
    search::{self, Filters, Target, query::Query},
};
use edgewit_security::{
    Subject,
    action::{Body, RESIZE, Required},
    user::User,
};
use serde_json::{Map, Value};

use super::Caller;
use crate::error::OpenSearchError;

/// OpenSearch's answer to an update of a document under document- or field-level security.
pub const UPDATE_REFUSED: &str =
    "Update is not supported when FLS or DLS or Fieldmasking is activated";

/// Its answer to a copy of such an index into a new one, which would not be restricted.
pub const RESIZE_REFUSED: &str =
    "Resize is not supported when FLS or DLS or Fieldmasking is activated";

/// The read actions that apply restrictions; every other `indices:data/read/…` action is refused on a restricted index.
const APPLIED: &[&str] = &[
    "indices:data/read/search",
    // The search that the template makes comes with the restrictions (ADR 0220).
    "indices:data/read/search/template",
    "indices:data/read/get",
    "indices:data/read/mget",
    "indices:data/read/field_caps",
    "indices:data/read/changes",
];

/// The write actions that read the documents they change, refused on a restricted index.
const READING_WRITES: &[&str] = &[
    "indices:data/write/delete/byquery",
    "indices:data/write/update/byquery",
];

/// What the signed-in user may read.
#[derive(Clone, Default)]
pub struct Reader(Option<Arc<Subject>>);

impl Reader {
    /// The reader for `caller`; without one (security off), everything can be read.
    #[must_use]
    pub fn new(caller: Option<&Caller>) -> Self {
        Self(caller.map(|caller| Arc::clone(&caller.0)))
    }

    /// The reader for `subject`, as another node of the cluster rebuilt it.
    #[must_use]
    pub fn of(subject: Arc<Subject>) -> Self {
        Self(Some(subject))
    }

    /// The signed-in user, when security is on.
    #[must_use]
    pub fn user(&self) -> Option<&User> {
        self.0.as_ref().map(|subject| &subject.user)
    }

    /// The signed-in user and its privileges, when security is on.
    #[must_use]
    pub fn subject(&self) -> Option<&Subject> {
        self.0.as_deref()
    }

    /// Whether the user's roles restrict documents or fields of any index.
    #[must_use]
    pub fn restricts(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|subject| subject.privileges.restricts())
    }

    /// The restriction on the index `meta`, by its name, one of its aliases or its data stream.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a `dls` query that does not parse.
    pub fn restriction(&self, meta: &IndexMeta) -> Result<Option<Restriction>, IndexError> {
        let Some(subject) = &self.0 else {
            return Ok(None);
        };
        let Some(stated) = subject.privileges.restriction(&names_of(meta)) else {
            return Ok(None);
        };
        let queries = stated
            .queries
            .iter()
            .map(|text| parse(text))
            .collect::<Result<Vec<Query>, IndexError>>()?;
        let mut restriction = Restriction::new(queries, &stated.fields);
        restriction.masks = stated.masks().map(|masks| Masked(Arc::new(Masking(masks))));
        Ok(Some(restriction))
    }

    /// The restrictions on the indices of `metas`.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`].
    pub fn restrictions<'a>(
        &self,
        metas: impl IntoIterator<Item = &'a IndexMeta>,
    ) -> Result<Restrictions, IndexError> {
        let mut out = Restrictions::new();
        if self.restricts() {
            for meta in metas {
                if !out.contains_key(&meta.name)
                    && let Some(restriction) = self.restriction(meta)?
                {
                    out.insert(meta.name.clone(), restriction);
                }
            }
        }
        Ok(out)
    }

    /// Those of `names`, fields of `meta`, that the user may read.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`].
    pub fn fields(
        &self,
        meta: &IndexMeta,
        mut names: Vec<String>,
    ) -> Result<Vec<String>, IndexError> {
        if !names.is_empty()
            && let Some(rule) = self
                .restriction(meta)?
                .and_then(|restriction| restriction.fields)
        {
            names.retain(|name| rule.shows(name));
        }
        Ok(names)
    }

    /// The `_source` of document `id` of `meta` (on `shard`) as the user may read it, or `None` when the restriction
    /// hides the document. A document the restriction's query has to see is found once it is refreshed, as a search
    /// finds it.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`], and of the search that checks the query.
    pub fn document(
        &self,
        meta: &IndexMeta,
        shard: &Arc<edgewit_core::shard::Shard>,
        id: &str,
        source: Map<String, Value>,
    ) -> Result<Option<Map<String, Value>>, IndexError> {
        let Some(restriction) = self.restriction(meta)? else {
            return Ok(Some(source));
        };
        if let Some(query) = restriction.query {
            let this = Query::Bool(search::query::Bool {
                filter: vec![
                    Query::Ids {
                        values: vec![id.to_owned()],
                        boost: 1.0,
                    },
                    query,
                ],
                boost: 1.0,
                ..search::query::Bool::default()
            });
            let target = (meta.clone(), Arc::clone(shard));
            if search::count_filtered(&[target], &this, &Filters::new())? == 0 {
                return Ok(None);
            }
        }
        let shown = match restriction.fields {
            Some(rule) => rule.source(source),
            None => source,
        };
        Ok(Some(match restriction.masks {
            Some(masks) => restrict::mask::source(&*masks.0, &meta.mappings, shown),
            None => shown,
        }))
    }
}

/// The names by which roles restrict the index `meta`: its own, its aliases' and its data stream's.
fn names_of(meta: &IndexMeta) -> Vec<&str> {
    let aliases = meta.aliases.keys().map(String::as_str);
    std::iter::once(meta.name.as_str())
        .chain(aliases)
        .chain(meta.stream())
        .collect()
}

/// The security plugin's masks, as a search applies them.
#[derive(Debug)]
struct Masking(edgewit_security::mask::Masks);

impl Mask for Masking {
    fn masks(&self, path: &str) -> bool {
        self.0.masks(path)
    }

    fn mask(&self, path: &str, value: &str) -> Option<String> {
        self.0.mask(path, value)
    }
}

/// The shards and alias filters a search of `expression` runs on, as [`Engine::search_targets`] gives them, with the
/// restrictions `reader` has on their indices applied.
///
/// # Errors
///
/// Those of [`Engine::search_targets`] and [`Reader::restriction`], and `illegal_argument_exception` for a restricted
/// rollup index, which cannot apply them.
pub fn targets(
    engine: &Engine,
    reader: &Reader,
    expression: &str,
) -> Result<(Vec<Target>, Filters), IndexError> {
    let (targets, filters) = engine.search_targets(expression)?;
    let restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
    refuse_rollups(targets.iter().map(|(meta, _)| meta), &restrictions)?;
    Ok(restrict::apply(targets, filters, &restrictions))
}

/// [`targets`] for an answer that shows its query: the hidden fields stay hidden, but the `dls` queries are left out,
/// as they may name what the user is not to know. Nothing that reads documents may use these.
///
/// # Errors
///
/// Those of [`targets`].
pub fn targets_to_show(
    engine: &Engine,
    reader: &Reader,
    expression: &str,
) -> Result<(Vec<Target>, Filters), IndexError> {
    let (targets, filters) = engine.shown_targets(expression)?;
    let mut restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
    refuse_rollups(targets.iter().map(|(meta, _)| meta), &restrictions)?;
    for restriction in restrictions.values_mut() {
        restriction.query = None;
    }
    Ok(restrict::apply(targets, filters, &restrictions))
}

/// Refuses a search of a rollup index among `metas` that `restrictions` restrict: rollups cannot apply them.
///
/// # Errors
///
/// `illegal_argument_exception` naming the rollup index.
pub fn refuse_rollups<'a>(
    metas: impl IntoIterator<Item = &'a IndexMeta>,
    restrictions: &Restrictions,
) -> Result<(), IndexError> {
    match metas
        .into_iter()
        .find(|meta| meta.settings.rollup_index && restrictions.contains_key(&meta.name))
    {
        Some(meta) => Err(IndexError::illegal_argument(format!(
            "a search of rollup index [{}] is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields)",
            meta.name
        ))),
        None => Ok(()),
    }
}

/// Refuses a search whose aggregations, sorts, collapsing, suggestions or scripts read a field masked on one of
/// the restricted `metas`: they read the field's indexed values, which Edgewit does not mask (ADR 0040). Refuses
/// suggestions too where documents are hidden: they are words of all the documents (ADR 0164).
///
/// # Errors
///
/// The 403 `security_exception` naming what reads the values and the index.
pub fn refuse_unsafe<'a>(
    metas: impl IntoIterator<Item = &'a IndexMeta>,
    raw: &[u8],
) -> Result<(), IndexError> {
    let mut restricted = metas
        .into_iter()
        .filter(|meta| meta.shown_documents.is_some() || meta.masked_fields.is_some())
        .peekable();
    if restricted.peek().is_none() {
        return Ok(());
    }
    let body: Value = serde_json::from_slice(raw).unwrap_or(Value::Null);
    for meta in restricted {
        // What `profile` counts and shows has the query that hides documents in it.
        let shows_all = ["suggest", "profile"];
        let shows_all = shows_all.iter().find(|name| {
            body.get(**name)
                .is_some_and(|value| *value != false && *value != "false")
        });
        if let (true, Some(name)) = (meta.shown_documents.is_some(), shows_all) {
            return Err(IndexError::security(format!(
                "[{name}] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [{}]",
                meta.name
            )));
        }
        if let Some(masks) = &meta.masked_fields
            && let Some(what) = restrict::mask::in_use(&*masks.0, &body)
        {
            return Err(IndexError::security(format!(
                "{what} is not supported by Edgewit yet for a user whose roles mask fields (masked_fields) on [{}]",
                meta.name
            )));
        }
    }
    Ok(())
}

/// A role's `dls` query, parsed.
fn parse(text: &str) -> Result<Query, IndexError> {
    let invalid = |err: IndexError| {
        IndexError::illegal_argument(format!(
            "a dls (document-level security) query of the user's roles is not a valid query: {}",
            err.reason
        ))
    };
    let node = search::request::body(text.as_bytes()).map_err(invalid)?;
    match node {
        Some(node) => search::query::parse(&node).map_err(invalid),
        None => Err(IndexError::illegal_argument(
            "a dls (document-level security) query of the user's roles is empty",
        )),
    }
}

/// Refuses a request that reads documents of an index `subject`'s roles restrict, when its endpoint cannot apply the
/// restriction yet.
///
/// # Errors
///
/// The 403 `security_exception` naming the request and the index.
pub fn refuse(
    catalog: &Catalog,
    subject: &Subject,
    required: &Required,
) -> Result<(), OpenSearchError> {
    if !subject.privileges.restricts() {
        return Ok(());
    }
    if required.body == Some(Body::Reindex) {
        return Err(unsupported("_reindex", None));
    }
    for (action, expression) in &required.indices {
        let reads = action.starts_with("indices:data/read/") && !APPLIED.contains(action);
        let update = *action == "indices:data/write/update";
        let resize = *action == RESIZE;
        if !(reads || update || resize || READING_WRITES.contains(action)) {
            continue;
        }
        if let Some(index) = restricted(catalog, subject, expression) {
            return Err(if update {
                OpenSearchError::security(UPDATE_REFUSED)
            } else if resize {
                OpenSearchError::security(RESIZE_REFUSED)
            } else {
                unsupported(action, Some(&index))
            });
        }
    }
    Ok(())
}

/// The first index `expression` resolves to that `subject`'s roles restrict.
#[must_use]
pub fn restricted(catalog: &Catalog, subject: &Subject, expression: &str) -> Option<String> {
    let names = catalog.resolve(expression).unwrap_or_default();
    names.into_iter().find(|name| {
        catalog
            .get(name)
            .is_some_and(|meta| subject.privileges.restriction(&names_of(&meta)).is_some())
    })
}

/// The 403 for a request that cannot apply document- or field-level security yet.
#[must_use]
pub fn unsupported(what: &str, index: Option<&str>) -> OpenSearchError {
    let on = index.map_or_else(String::new, |index| format!(" on [{index}]"));
    OpenSearchError::security(format!(
        "{what} is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields){on}"
    ))
}

#[cfg(test)]
mod tests;
