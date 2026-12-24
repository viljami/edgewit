//! The documents of a `percolate` query as an index in memory, whose doc ids are their places in the request.

use std::collections::{BTreeSet, HashSet};

use tantivy::{DocId, Score, Searcher, TERMINATED, query::EnableScoring};

use super::{Percolate, words};
use crate::{
    document::{self, Rules},
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    search::{
        aliased,
        column::Num,
        compile::{Context, compile, shard_error},
        query::Query,
    },
    store::memory::Memory,
};

/// The id that a document of a request has.
const ID: &str = "_temp_id";

pub struct Documents<'a> {
    searcher: Searcher,
    /// Of every field: whoever may read a saved query may know what it matches in their own document.
    mappings: &'a Mappings,
    /// Which saved queries to try.
    pub words: BTreeSet<String>,
    /// The words of each document as numbers.
    numbers: Vec<HashSet<i64>>,
}

impl<'a> Documents<'a> {
    /// The documents of `query`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a field that is no `percolator`, and for a document that the mapping does not take.
    pub fn read(ctx: &Context<'a>, query: &Percolate) -> Result<Self, IndexError> {
        let field = &query.field;
        match fields::lookup(ctx.mappings, field) {
            Some(FieldType::Percolator) => {}
            None => return Err(shard_error(ctx, format!("field [{field}] does not exist"))),
            Some(other) => {
                let kind = ctx.mappings.type_name(field, other);
                return Err(shard_error(
                    ctx,
                    format!(
                        "expected field [{field}] to be of type [percolator], but is of type [{kind}]"
                    ),
                ));
            }
        }
        let mappings = ctx.mappings.all_fields();
        let mut memory = Memory::new(ctx.searcher.schema(), ctx.schema)?;
        let mut words = BTreeSet::from([words::ANY.to_owned()]);
        let mut numbers = Vec::new();
        for source in &query.documents {
            let document = document::parse(source.as_bytes())?;
            document::check(&Rules::for_query(ctx), ID, &document)?;
            let values = fields::indexed(mappings, ID, source);
            let own: Vec<String> = values
                .iter()
                .flat_map(|(path, value)| words::of(path, value))
                .collect();
            numbers.push(own.iter().map(|word| words::number(word)).collect());
            words.extend(own);
            memory.add_whole(ID, source, &values)?;
        }
        Ok(Self {
            searcher: memory.searcher()?,
            mappings,
            words,
            numbers,
        })
    }

    /// Whether one of the documents has all of `words`, given as numbers.
    #[must_use]
    pub fn have(&self, words: &[Num]) -> bool {
        let has = |own: &HashSet<i64>, word: &Num| match word {
            Num::Int(word) => own.contains(word),
            _ => true,
        };
        self.numbers
            .iter()
            .any(|own| words.iter().all(|word| has(own, word)))
    }

    /// Calls `visit` with each document that `saved` matches, in order, and its score.
    ///
    /// # Errors
    ///
    /// Those of `saved`.
    pub fn each_match(
        &self,
        ctx: &Context<'_>,
        saved: &Query,
        is_scored: bool,
        visit: &mut dyn FnMut(DocId, Score),
    ) -> Result<(), IndexError> {
        let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
        let ctx = ctx
            .place()
            .context(self.mappings, (&self.searcher, ctx.schema), ctx.now);
        let ctx = &if is_scored { ctx } else { ctx.unscored() };
        let saved = aliased::query(saved, ctx.mappings, Some(ctx.names));
        let scoring = if is_scored {
            EnableScoring::enabled_from_searcher(&self.searcher)
        } else {
            EnableScoring::disabled_from_searcher(&self.searcher)
        };
        let weight = compile(&saved, ctx)?.weight(scoring).map_err(io)?;
        for reader in self.searcher.segment_readers() {
            let mut scorer = weight.scorer(reader, 1.0).map_err(io)?;
            let mut doc = scorer.doc();
            while doc != TERMINATED {
                visit(doc, if is_scored { scorer.score() } else { 1.0 });
                doc = scorer.advance();
            }
        }
        crate::stop::check()
    }
}
