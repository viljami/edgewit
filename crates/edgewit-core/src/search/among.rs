//! Which of some documents a query matches: what a change feed asks of a document-level security query (ADR 0171).

use std::collections::{BTreeMap, HashSet};

use tantivy::{
    DocAddress, DocId, DocSet as _, Searcher, SegmentOrdinal, TERMINATED,
    query::{EnableScoring, Query as _},
};

use super::{clauses, compile::Context, metadata::Names, nested::Nesting, now, query::Query};
use crate::{catalog::IndexMeta, error::IndexError, store::SchemaFields};

/// Those of `docs`, documents of `searcher` on shard `shard` of `meta`, that `query` matches.
///
/// # Errors
///
/// A query that does not compile against the index, or a failure reading it.
pub fn among(
    query: &Query,
    (meta, shard): (&IndexMeta, u32),
    (searcher, schema): (&Searcher, SchemaFields),
    docs: impl IntoIterator<Item = DocAddress>,
) -> Result<HashSet<DocAddress>, IndexError> {
    let ctx = Context {
        mappings: meta.mappings.searched(),
        searcher,
        schema,
        now: now(),
        index: &meta.name,
        uuid: &meta.uuid,
        names: Names::of(meta),
        limits: &meta.settings.limits,
        peers: crate::search::statistics::Peers::default(),
        nesting: Nesting::default(),
        role: meta.role(),
        shard,
        profile: None,
    };
    let compiled = clauses::compile(query, &ctx).map_err(|err| err.on_shard(&meta.name))?;
    let failed = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let weight = compiled
        .weight(EnableScoring::disabled_from_searcher(searcher))
        .map_err(failed)?;
    let mut segments: BTreeMap<SegmentOrdinal, Vec<DocId>> = BTreeMap::new();
    for doc in docs {
        segments
            .entry(doc.segment_ord)
            .or_default()
            .push(doc.doc_id);
    }
    let mut matched = HashSet::new();
    for (segment, mut docs) in segments {
        docs.sort_unstable();
        let mut scorer = weight
            .scorer(searcher.segment_reader(segment), 1.0)
            .map_err(failed)?;
        for doc in docs {
            if scorer.doc() < doc {
                scorer.seek(doc);
            }
            if scorer.doc() == TERMINATED {
                break;
            }
            if scorer.doc() == doc {
                matched.insert(DocAddress::new(segment, doc));
            }
        }
    }
    Ok(matched)
}
