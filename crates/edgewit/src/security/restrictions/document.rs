//! One document by its id, as its reader may see it.

use std::io;

use edgewit_core::{
    error::IndexError,
    matches::Matches,
    restrict::{self, Restriction},
    search::{
        Filters, Target,
        query::{Bool, Query},
    },
    store::StoredDoc,
};
use serde_json::{Map, Value};

use super::Reader;
use crate::documents::wanted::Found;

/// A document that its reader may see.
pub(crate) struct Document {
    /// As it is stored, hidden fields included: only its version, sequence number and routing are for the reader.
    pub stored: StoredDoc,
    /// `None` when the mappings turn `_source` off (ADR 0365).
    pub source: Option<Map<String, Value>>,
    /// The fields with values that did not fit them.
    pub ignored: Vec<String>,
}

impl Reader {
    /// Document `id` on `target`, found as `how` says, without what the user's roles hide; `None` when there is none,
    /// or when they hide all of it. Where they hide documents, it is read as the last refresh left it, as OpenSearch
    /// does: their query is checked on what is answered, not on an older version of it.
    ///
    /// # Errors
    ///
    /// Those of [`Reader::restriction`], and of the search that checks the query.
    pub(crate) fn document(
        &self,
        target: &Target,
        id: &str,
        how: Found,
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
        let Some((stored, ignored)) = found else {
            return Ok(None);
        };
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
        let rule = &meta.mappings.source;
        Ok(Some(Document {
            stored,
            source: rule.enabled.then(|| rule.of(source)),
            ignored,
        }))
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
