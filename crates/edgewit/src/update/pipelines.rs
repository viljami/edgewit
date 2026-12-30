//! An update whose document is known only once its script has run (ADR 0486) or the ingest pipelines of its index (ADR 0472).
//! Pipelines run on the whole document that the update leaves, and not
//! while the shard waits for them: the update is written when the document is still the one they ran on, else they run
//! again.

use std::sync::Arc;

use edgewit_core::{
    catalog::IndexMeta,
    document::{self, Routed, Rules},
    engine::Engine,
    error::{ErrorKind, IndexError},
    shard::{Change, Shard, Write, Written},
    store::StoredDoc,
    update::{Seen, UpdateRequest},
};
use serde_json::{Map, Value};

use crate::ingest::{Ingest, again::Whole};

/// How often the pipelines of an update run when other writes change its document each time.
const TRIES: usize = 100;

/// An update by a script, or of a document of an index with pipelines.
pub(super) struct Update<'a> {
    pub engine: &'a Engine,
    pub ingest: &'a Ingest,
    pub request: &'a UpdateRequest,
    /// The index or alias that the request names.
    pub index: &'a str,
    pub id: &'a str,
    pub routing: Option<&'a str>,
    pub has_pipelines: bool,
    /// Keeps the document as the pipelines get it, which is what OpenSearch shows.
    pub seen: Option<&'a Seen>,
}

/// The document that pipelines ran on, and what they left of it.
struct Ran {
    of: Map<String, Value>,
    left: Map<String, Value>,
}

impl Update<'_> {
    /// Writes the update to `shard` of the index `meta`; `None` when a pipeline drops the document.
    ///
    /// # Errors
    ///
    /// Those of the update and of its pipelines, and a version conflict when other writes keep coming first.
    pub fn write(
        &self,
        mut meta: IndexMeta,
        mut shard: Arc<Shard>,
    ) -> Result<Option<Written>, IndexError> {
        let mut ran = None;
        for _ in 0..TRIES {
            let document = match self.attempt(&meta, &shard, ran.take())? {
                Attempt::Written(written) => return Ok(Some(written)),
                Attempt::Wants(document) => document,
            };
            let left = if self.has_pipelines {
                self.pipelines(&document)?
            } else {
                Some(document.clone())
            };
            let Some(left) = left else {
                return Ok(None);
            };
            let is_mapped = self
                .engine
                .map_dynamic(&meta, self.id, Routed::Part, &left)?
                .is_some();
            if is_mapped {
                (meta, shard) = self
                    .engine
                    .index_routed(self.index, self.id, self.routing)?;
            }
            ran = Some(Ran { of: document, left });
        }
        Err(IndexError::of(
            ErrorKind::VersionConflictEngineException,
            format!(
                "[{}]: version conflict, the document changed {TRIES} times while its ingest pipelines ran",
                self.id
            ),
        ))
    }

    /// What the pipelines leave of `document`.
    fn pipelines(
        &self,
        document: &Map<String, Value>,
    ) -> Result<Option<Map<String, Value>>, IndexError> {
        let source = serde_json::to_string(document).map_err(std::io::Error::other)?;
        let whole = Whole {
            index: self.index,
            id: self.id,
            routing: self.routing,
            source: &source,
        };
        let left = self.ingest.again(self.engine, &[whole], None).pop();
        let left = left.unwrap_or(Ok(None))?;
        left.map(|left| document::parse(left.as_bytes()))
            .transpose()
    }

    /// Writes the update if the pipelines `ran` on what it makes of the document as it is now, or if they need not run.
    fn attempt(
        &self,
        meta: &IndexMeta,
        shard: &Shard,
        ran: Option<Ran>,
    ) -> Result<Attempt, IndexError> {
        let rules = Rules::of(meta).routed_by(self.routing);
        let mut wanted = None;
        let change = |current: Option<&StoredDoc>| {
            let change = self.request.change_through(
                &rules,
                (self.id, current),
                (&meta.name, &meta.uuid),
                |document| match ran {
                    Some(ran) if ran.of == document => {
                        self.show(&Change::Index(Value::Object(document).to_string()), None);
                        Ok(Some(ran.left))
                    }
                    None if !self.has_pipelines
                        && meta.mappings.dynamic_fields(&document)?.is_none() =>
                    {
                        self.show(
                            &Change::Index(Value::Object(document.clone()).to_string()),
                            None,
                        );
                        Ok(Some(document))
                    }
                    _ => {
                        wanted = Some(document);
                        Ok(None)
                    }
                },
            )?;
            if wanted.is_none() && change == Change::Noop {
                self.show(&change, current);
            }
            Ok(change)
        };
        let term = shard.primary_term();
        let guarded = self
            .request
            .if_match
            .guard(meta, self.id, term, Box::new(change));
        let write = Write::new(self.id.to_owned(), guarded).routed(self.routing.map(str::to_owned));
        let written = shard.write_one(write.updating())?;
        Ok(match wanted {
            Some(document) => Attempt::Wants(document),
            None => Attempt::Written(written),
        })
    }

    fn show(&self, change: &Change, current: Option<&StoredDoc>) {
        if let Some(seen) = self.seen {
            seen.keep(change, current);
        }
    }
}

/// What came of a try to write an update.
enum Attempt {
    Written(Written),
    /// The pipelines have to run on this document first.
    Wants(Map<String, Value>),
}
