//! The index blocks `index.blocks.*` (ADR 0150): what an index refuses while one is on.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/blocks/>

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{IndexSettings, READ_ONLY_ALLOW_DELETE, Update, boolean};
use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
};

/// The first version whose nodes know the blocks other than `read_only_allow_delete`.
pub const SINCE: (u64, u64) = (7, 9);

const PREFIX: &str = "index.blocks.";

/// The block of an index searched from a snapshot, which no setting turns on.
const REMOTE: &str = "remote_snapshot";

/// The block of an index that has only search copies, which `_scale` turns on, and the one before it.
pub const SEARCH_ONLY: &str = "search_only";
const SCALING: &str = "scaling";

/// The settings such an index takes, and how the others it takes start.
const PLACEMENT: [&str; 5] = [
    "index.highlight.max_analyzed_offset",
    "index.max_regex_length",
    "index.max_result_window",
    "index.max_terms_count",
    "index.number_of_replicas",
];
const PLACEMENTS: [&str; 2] = ["index.routing.allocation.", "index.search.slowlog."];

fn is_placement(key: &str) -> bool {
    PLACEMENT.contains(&key) || PLACEMENTS.iter().any(|prefix| key.starts_with(prefix))
}

/// The blocks a client sets, as given; `None` for the default, off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    write: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<bool>,
    /// The index has only the copies that search: `_scale` sets it (ADR 0144).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    search_only: Option<bool>,
    /// `_scale` is about to set it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    scaling: bool,
}

/// What a request does to an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// It writes documents.
    Write,
    /// It deletes documents: the flood stage block lets it through (ADR 0056).
    Delete,
    /// It reads documents.
    Read,
    /// It shows settings, mappings, aliases or statistics.
    MetadataRead,
    /// It changes settings, mappings or segments.
    MetadataWrite,
    /// It deletes the index, or changes its aliases, or settings that say where its copies go and how it is searched: an
    /// index searched from a snapshot takes these alone (ADR 0143).
    Placement,
}

/// One kind of block.
struct Kind {
    /// The setting's name after `index.blocks.`.
    name: &'static str,
    id: u16,
    description: &'static str,
    /// What `GET /_cluster/state/blocks` says it blocks.
    levels: &'static [&'static str],
    /// What it refuses.
    refuses: &'static [Level],
}

/// Every kind, in the order OpenSearch's messages name them.
const KINDS: [Kind; 8] = [
    Kind {
        name: SEARCH_ONLY,
        id: 20,
        description: "index scaled down",
        levels: &["write"],
        refuses: &[Level::Write, Level::Delete],
    },
    Kind {
        name: SCALING,
        id: 20,
        description: "index preparing to scale down",
        levels: &["write"],
        refuses: &[Level::Write, Level::Delete],
    },
    Kind {
        name: REMOTE,
        id: 13,
        description: "remote index is read-only",
        levels: &["metadata_write", "write"],
        refuses: &[Level::Write, Level::Delete, Level::MetadataWrite],
    },
    Kind {
        name: "read_only_allow_delete",
        id: 12,
        description: "disk usage exceeded flood-stage watermark, index has read-only-allow-delete block",
        levels: &["metadata_write", "write"],
        refuses: &[Level::Write],
    },
    Kind {
        name: "metadata",
        id: 9,
        description: "index metadata (api)",
        levels: &["metadata_read", "metadata_write"],
        refuses: &[Level::MetadataRead, Level::MetadataWrite, Level::Placement],
    },
    Kind {
        name: "read_only",
        id: 5,
        description: "index read-only (api)",
        levels: &["metadata_write", "write"],
        refuses: &[
            Level::Write,
            Level::Delete,
            Level::MetadataWrite,
            Level::Placement,
        ],
    },
    Kind {
        name: "write",
        id: 8,
        description: "index write (api)",
        levels: &["write"],
        refuses: &[Level::Write, Level::Delete],
    },
    Kind {
        name: "read",
        id: 7,
        description: "index read (api)",
        levels: &["read"],
        refuses: &[Level::Read],
    },
];

/// Whether `change`, by its `index.` key, is one that a block on metadata lets through when it comes alone: it can
/// lift the block.
fn lifts(key: &str) -> bool {
    key.strip_prefix(PREFIX).is_some_and(|name| {
        KINDS.iter().any(|kind| {
            kind.name == name && (kind.id == 12 || kind.refuses.contains(&Level::MetadataWrite))
        })
    })
}

impl Update {
    /// The level this change needs: none when it only sets or lifts one block on metadata, as in OpenSearch.
    #[must_use]
    pub fn level(&self) -> Option<Level> {
        match self.entries() {
            [(key, _)] if lifts(key) => None,
            all if all.iter().all(|(key, _)| is_placement(key)) => Some(Level::Placement),
            _ => Some(Level::MetadataWrite),
        }
    }

    /// Whether it turns on a block that nodes from before [`SINCE`] do not know.
    #[must_use]
    pub fn blocks(&self) -> bool {
        self.entries().iter().any(|(key, value)| {
            key.starts_with(PREFIX)
                && key != READ_ONLY_ALLOW_DELETE
                && value.as_deref() == Some("true")
        })
    }

    /// The change `PUT /{index}/_block/{name}` makes.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for an unknown block, and `action_request_validation_exception` for
    /// the one that only the disk monitor sets.
    pub fn block(name: &str) -> Result<Self, IndexError> {
        let key = format!("{PREFIX}{name}");
        if key == READ_ONLY_ALLOW_DELETE {
            return Err(IndexError::validation(
                "read_only_allow_delete block is for internal use only",
            ));
        }
        if [REMOTE, SEARCH_ONLY, SCALING].contains(&name)
            || KINDS.iter().all(|kind| kind.name != name)
        {
            return Err(IndexError::illegal_argument(format!(
                "No block found with name {name}"
            )));
        }
        Ok(Self::one(key, "true"))
    }
}

impl Blocks {
    fn get(&self, name: &str) -> Option<bool> {
        match name {
            "metadata" => self.metadata,
            "read_only" => self.read_only,
            "write" => self.write,
            "read" => self.read,
            SEARCH_ONLY => self.search_only,
            _ => None,
        }
    }

    /// Whether the block `write` is on.
    #[must_use]
    pub fn stops_writes(&self) -> bool {
        self.write == Some(true)
    }

    /// Whether the block `read` is on, as while an index is filled as the copy of another.
    #[must_use]
    pub fn stops_reads(&self) -> bool {
        self.read == Some(true)
    }

    /// Whether the index has only its search copies.
    #[must_use]
    pub fn is_search_only(&self) -> bool {
        self.search_only == Some(true)
    }

    /// Whether `_scale` is about to leave the index only its search copies.
    #[must_use]
    pub fn is_scaling(&self) -> bool {
        self.scaling
    }

    /// Refuses writes while `_scale` leaves the index only its search copies, or no longer.
    pub fn scale(&mut self, scaling: bool) {
        self.scaling = scaling;
    }

    /// Leaves the index only its search copies, or gives it all of them.
    pub fn search_only(&mut self, only: bool) {
        self.scaling = false;
        self.search_only = Some(only);
    }

    /// Whether one is on.
    #[must_use]
    pub fn any(&self) -> bool {
        KINDS.iter().any(|kind| self.get(kind.name) == Some(true))
    }

    /// Sets the setting `key`; `false` when it is not one of these.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let block = match key.strip_prefix(PREFIX) {
            Some("metadata") => &mut self.metadata,
            Some("read_only") => &mut self.read_only,
            Some("write") => &mut self.write,
            Some("read") => &mut self.read,
            Some(SEARCH_ONLY) => {
                return Err(IndexError::illegal_argument(format!(
                    "[{key}] is set by [POST /{{index}}/_scale]"
                )));
            }
            _ => return Ok(false),
        };
        *block = value.map(boolean).transpose()?;
        Ok(true)
    }
}

impl IndexSettings {
    fn has(&self, kind: &Kind) -> bool {
        match kind.id {
            12 => self.read_only_allow_delete,
            13 => self.searchable.is_some(),
            20 if kind.name == SCALING => self.blocks.scaling,
            _ => self.blocks.get(kind.name) == Some(true),
        }
    }

    /// Refuses what `level` says a request does to index `name` while a block is on that refuses it.
    ///
    /// # Errors
    ///
    /// OpenSearch's `cluster_block_exception`: 403, or 429 for the flood stage block alone (ADR 0056).
    pub fn allow(&self, name: &str, level: Level) -> Result<(), IndexError> {
        match self.refusal(name, level) {
            Some(reason) => Err(IndexError::of(ErrorKind::ClusterBlockException, reason)),
            None => Ok(()),
        }
    }

    fn refusal(&self, name: &str, level: Level) -> Option<String> {
        let blocks: Vec<String> = KINDS
            .iter()
            .filter(|kind| kind.refuses.contains(&level) && self.has(kind))
            .map(|kind| {
                let status = if kind.id == 12 {
                    "TOO_MANY_REQUESTS"
                } else {
                    "FORBIDDEN"
                };
                format!("{status}/{}/{}", kind.id, kind.description)
            })
            .collect();
        (!blocks.is_empty()).then(|| format!("index [{name}] blocked by: [{}];", blocks.join(", ")))
    }

    /// The blocks as `GET /{index}/_settings` shows them under `blocks`, those given only.
    pub(crate) fn render_blocks(&self) -> Option<Value> {
        let shown: serde_json::Map<String, Value> = KINDS
            .iter()
            .filter_map(|kind| {
                let given = match kind.id {
                    12 => self.read_only_allow_delete.then_some(true),
                    _ => self.blocks.get(kind.name),
                }?;
                Some((kind.name.to_owned(), given.to_string().into()))
            })
            .collect();
        (!shown.is_empty()).then(|| shown.into())
    }

    /// The blocks that are on as `GET /_cluster/state/blocks` shows them, by their ids.
    pub fn block_states(&self) -> impl Iterator<Item = (String, Value)> {
        KINDS.iter().filter(|kind| self.has(kind)).map(|kind| {
            let state = serde_json::json!({
                "description": kind.description,
                "retryable": false,
                "levels": kind.levels,
            });
            (kind.id.to_string(), state)
        })
    }
}

/// [`IndexSettings::allow`] for a request on all of `indices`: the error names each blocked one.
///
/// # Errors
///
/// Those of [`IndexSettings::allow`].
pub fn check<'a>(
    indices: impl IntoIterator<Item = &'a IndexMeta>,
    level: Level,
) -> Result<(), IndexError> {
    let reasons: Vec<String> = indices
        .into_iter()
        .filter_map(|meta| meta.settings.refusal(&meta.name, level))
        .collect();
    if reasons.is_empty() {
        return Ok(());
    }
    Err(IndexError::of(
        ErrorKind::ClusterBlockException,
        reasons.concat(),
    ))
}

#[cfg(test)]
mod tests;
