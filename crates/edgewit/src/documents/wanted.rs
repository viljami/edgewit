//! What a read of one document asks for besides its id: `GET /{index}/_doc/{id}`, `/{index}/_source/{id}` and each entry
//! of `_mget`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use std::{io, time::Instant};

use edgewit_core::{
    error::IndexError, if_version::IfVersion, search::source::SourceFilter, shard::Shard,
    store::StoredDoc,
};

use super::if_match::number;
use crate::{error::OpenSearchError, params, preference::Preference};

/// The parameters that say which part of a document is shown.
pub(crate) const SOURCE: [&str; 3] = ["_source", "_source_includes", "_source_excludes"];

/// The part of a document a read shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub source: Option<SourceFilter>,
    /// The names in `stored_fields`.
    pub stored: Option<Vec<String>>,
}

impl Shown {
    /// What `query` asks for.
    pub fn parse(query: &[(String, String)]) -> Result<Self, IndexError> {
        let given = SOURCE
            .iter()
            .any(|name| params::last(query, name).is_some());
        let stored = params::last(query, "stored_fields").map(list);
        Ok(Self {
            source: given.then(|| url_source(query)).transpose()?,
            stored,
        })
    }

    /// What `query` asks an answer about a document to show of it, which is nothing unless it says so.
    pub fn beside(query: &[(String, String)]) -> Result<Option<Self>, IndexError> {
        let shown = Self::parse(query)?;
        let asks = shown.stored.is_some() || shown.filter().enabled && shown.source.is_some();
        Ok(asks.then_some(shown))
    }

    /// The names in `stored_fields`, if any.
    pub fn names(&self) -> &[String] {
        self.stored.as_deref().unwrap_or_default()
    }

    /// Whether it asks for nothing that is kept in the document, which leaves out its `_routing` and `_ignored` as well.
    pub fn is_empty(&self) -> bool {
        self.names().is_empty() && !self.filter().enabled
    }

    /// The filter of `_source`: with `stored_fields` alone it is shown only when they name it.
    pub fn filter(&self) -> SourceFilter {
        self.source.clone().unwrap_or_else(|| SourceFilter {
            enabled: self
                .stored
                .as_ref()
                .is_none_or(|names| names.iter().any(|name| name == "_source")),
            ..SourceFilter::default()
        })
    }
}

/// How a read finds its document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Found {
    /// Refresh the shard first.
    refresh: bool,
    /// See writes that no refresh has shown yet.
    realtime: bool,
}

impl Found {
    /// As the last refresh left it.
    pub const REFRESHED: Self = Self {
        refresh: false,
        realtime: false,
    };

    /// What `query` asks for.
    pub fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        Ok(Self {
            refresh: params::boolean(query, "refresh")?.unwrap_or(false),
            realtime: params::boolean(query, "realtime")?.unwrap_or(true),
        })
    }

    /// Refreshes `shard` when asked to.
    pub fn refresh(self, shard: &Shard) -> io::Result<()> {
        if self.refresh {
            shard.refresh_asked()?;
        }
        Ok(())
    }

    /// Document `id` in `shard`, with its `_ignored`.
    pub fn read(self, shard: &Shard, id: &str) -> io::Result<Option<(StoredDoc, Vec<String>)>> {
        self.refresh(shard)?;
        let since = Instant::now();
        let read = if self.realtime {
            shard.get_shown(id)
        } else {
            shard.get_refreshed(id)
        }?;
        shard.counters.got(read.is_some(), since.elapsed());
        Ok(read)
    }
}

/// `version` and `version_type`.
pub(crate) fn version(query: &[(String, String)]) -> Result<IfVersion, OpenSearchError> {
    let mut expected = IfVersion::default();
    if let Some(version) = number(query, "version", "long")? {
        expected.set_version(version);
    }
    if let Some(kind) = params::last(query, "version_type") {
        expected.set_type(kind)?;
    }
    Ok(expected)
}

/// Refuses a `preference` OpenSearch does not know. Each document is read from its primary, whatever it says.
pub(crate) fn check_preference(query: &[(String, String)]) -> Result<(), IndexError> {
    Preference::parse(query).map(drop)
}

/// The `_source` filter of the URL, if it has one.
///
/// # Errors
///
/// Those of [`url_source`].
pub(crate) fn given_source(query: &[(String, String)]) -> Result<Option<SourceFilter>, IndexError> {
    let is_given = SOURCE
        .iter()
        .any(|name| params::last(query, name).is_some());
    is_given.then(|| url_source(query)).transpose()
}

/// The `_source` filter the URL asks for.
///
/// # Errors
///
/// `illegal_argument_exception` for a pattern both included and excluded.
pub(crate) fn url_source(query: &[(String, String)]) -> Result<SourceFilter, IndexError> {
    let mut filter = match params::last(query, "_source") {
        None | Some("" | "true") => SourceFilter::default(),
        Some("false") => SourceFilter {
            enabled: false,
            ..SourceFilter::default()
        },
        Some(patterns) => SourceFilter {
            includes: list(patterns),
            ..SourceFilter::default()
        },
    };
    if let Some(includes) = params::last(query, "_source_includes") {
        filter.includes = list(includes);
    }
    if let Some(excludes) = params::last(query, "_source_excludes") {
        filter.excludes = list(excludes);
    }
    filter.checked()
}

fn list(value: &str) -> Vec<String> {
    value
        .split(',')
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;
