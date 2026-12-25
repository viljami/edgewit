//! `_validate/query` (ADR 0045): whether a query parses and builds on each index, and how Lucene would show it.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>

use super::metadata::Names;
use super::{
    Filters, Target, aliased, compile,
    describe::{describe, expanded},
    filtered,
    nested::Nesting,
    now, uncreated,
};
use crate::error::{ErrorKind, IndexError};

/// One shard's answer: the query as Lucene shows it, or why it does not build there.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub index: String,
    pub uuid: String,
    pub shard: u32,
    pub result: Result<String, IndexError>,
}

/// Builds `query` on each of `targets`, through its alias filter: on every shard with `all_shards`, else on the first
/// shard of each index, as OpenSearch asks one shard per index.
#[must_use]
pub fn validate(
    targets: &[Target],
    query: &super::query::Query,
    filters: &Filters,
    all_shards: bool,
) -> Vec<Checked> {
    let now = now();
    // The query is only built, so there is no document to look for.
    let none = [super::query::Query::Ids {
        values: Vec::new(),
        boost: 1.0,
    }];
    let mut checked: Vec<Checked> = Vec::new();
    for (meta, shard) in targets {
        if !all_shards && checked.iter().any(|done| done.index == meta.name) {
            continue;
        }
        let query = filtered(query, filters, &meta.name);
        let query = &*aliased::query(&query, &meta.mappings, Some(Names::of(meta)));
        let searcher = shard.searcher();
        let ctx = compile::Context {
            nesting: Nesting::default().within(&none),
            ..compile::Context::of((meta, shard), &searcher, now)
        };
        let result =
            compile::compile(query, &ctx).map(|_| describe(&expanded(query, &ctx), &meta.mappings));
        let result = result.map_err(|error| match error.kind {
            ErrorKind::QueryShardException => error,
            _ => uncreated::by(&ctx, error),
        });
        checked.push(Checked {
            index: meta.name.clone(),
            uuid: meta.uuid.clone(),
            shard: shard.number(),
            result,
        });
    }
    checked
}

/// An error of a body that does not parse as `_validate/query?explain=true` shows it: with all its causes, and under a
/// `ParsingException[Failed to parse]` when the query's parser has not given it itself.
#[must_use]
pub fn unparsed(error: IndexError) -> String {
    if error.kind == ErrorKind::ParsingException {
        return error.detailed();
    }
    IndexError::of(ErrorKind::ParsingException, "Failed to parse")
        .with_caused_by(error)
        .detailed()
}
