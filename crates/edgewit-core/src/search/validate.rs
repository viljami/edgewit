//! `_validate/query` (ADR 0045): whether a query parses and builds on each index, and how Lucene would show it.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>

use super::{
    Filters, Target, aliased, compile,
    describe::{describe, expanded},
    filtered,
    nested::Nesting,
    now,
};
use crate::error::IndexError;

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
        let query = &*aliased::query(&query, &meta.mappings);
        let searcher = shard.searcher();
        let ctx = compile::Context {
            mappings: &meta.mappings,
            searcher: &searcher,
            schema: shard.schema_fields(),
            now,
            index: &meta.name,
            uuid: &meta.uuid,
            limits: &meta.settings.limits,
            peers: &[],
            nesting: Nesting::default().within(&none),
            shard: shard.number(),
        };
        let result =
            compile::compile(query, &ctx).map(|_| describe(&expanded(query, &ctx), &meta.mappings));
        checked.push(Checked {
            index: meta.name.clone(),
            uuid: meta.uuid.clone(),
            shard: shard.number(),
            result,
        });
    }
    checked
}

/// OpenSearch's Java name of an error type: `query_shard_exception` is `QueryShardException`.
#[must_use]
pub fn java_name(kind: &str) -> String {
    kind.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect()
}

/// An error as `_validate/query?explain=true` shows it: `ParsingException[reason]`.
#[must_use]
pub fn shown(error: &IndexError) -> String {
    format!("{}[{}]", java_name(error.kind.as_str()), error.reason)
}

#[cfg(test)]
mod tests;
