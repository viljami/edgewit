//! One document by its id, as its reader may see it.

use std::io;

use edgewit_core::{
    error::IndexError,
    matches::Matches,
    restrict::{self, Restriction},
    search::{
        Filters, Target,
        fetch_fields::stored,
        query::{Bool, Query},
    },
    store::StoredDoc,
};
use serde_json::{Map, Value};

use super::Reader;
use crate::documents::wanted::{Found, Shown};

/// A document that its reader may see.
pub(crate) struct Document {
    /// As it is stored, hidden fields included: only its version, sequence number and routing are for the reader.
    pub stored: StoredDoc,
    /// `None` when the mappings turn `_source` off (ADR 0365).
    pub source: Option<Map<String, Value>>,
    /// The fields among those asked for that the index has stored.
    pub fields: Map<String, Value>,
    /// The fields with values that did not fit them.
    pub ignored: Vec<String>,
}

impl Reader {
    /// Document `id` on `target`, found as `how` says, with what `shown` asks for and without what the user's roles
    /// hide; `None` when there is none, or when they hide all of it. Where they hide documents, it is read as the last refresh left it, as OpenSearch
    /// does: their query is checked on what is answered, not on an older version of it.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`], and of the search that checks the query.
    pub(crate) fn document(
        &self,
        target: &Target,
        id: &str,
        (how, shown): (Found, &Shown),
    ) -> Result<Option<Document>, IndexError> {
        let (meta, shard) = target;
        let restriction = self.restriction(meta)?.unwrap_or_default();
        let found = match &restriction.query {
            Some(query) => {
                how.refresh(shard)?;
                Matches::of(target, &only(id, query), &Filters::new(), 1)?.first()?
            }
            None => how.read(shard, id)?,
        };
        let Some((mut stored, mut ignored)) = found else {
            return Ok(None);
        };
        if shown.is_empty() {
            stored.routing = None;
            ignored.clear();
        }
        let source = serde_json::from_str(&stored.source).map_err(io::Error::other)?;
        let Restriction { fields, masks, .. } = restriction;
        let (source, ignored) = match fields {
            Some(rule) => {
                let shown = ignored.into_iter().filter(|name| rule.shows(name));
                (rule.source(source), shown.collect())
            }
            None => (source, ignored),
        };
        let source = match masks {
            Some(masks) => restrict::mask::source(&*masks.0, &meta.mappings, source),
            None => source,
        };
        let names = shown.names();
        let fields = if names.is_empty() {
            Map::new()
        } else {
            let whole = Value::Object(source.clone()).to_string();
            stored::of_document(&meta.mappings, (id, &whole), names)?
        };
        let rule = &meta.mappings.source;
        Ok(Some(Document {
            stored,
            fields,
            source: rule.enabled.then(|| rule.of(source)),
            ignored,
        }))
    }

    /// `target` with the fields that the user may read, as the user sees them.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`].
    pub(crate) fn seen(&self, (meta, shard): Target) -> Result<Target, IndexError> {
        let restrictions = self.restrictions([&meta])?;
        Ok((restrict::restrict_meta(meta, &restrictions), shard))
    }

    /// Whether the user's roles hide document `id` of `target`, which [`Self::seen`] gave, as the last refresh left it.
    ///
    /// # Errors
    ///
    /// Those of the search that checks their query.
    pub(crate) fn hides(target: &Target, id: &str) -> Result<bool, IndexError> {
        let Some(query) = target.0.role() else {
            return Ok(false);
        };
        let found = Matches::of(target, &only(id, query), &Filters::new(), 1)?.first()?;
        Ok(found.is_none())
    }
}

/// Document `id`, if `query` matches it.
fn only(id: &str, query: &Query) -> Query {
    let this = Query::Ids {
        values: vec![id.to_owned()],
        boost: 1.0,
    };
    Query::Bool(Bool {
        filter: vec![this, query.clone()],
        boost: 1.0,
        ..Bool::default()
    })
}
