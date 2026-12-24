//! What a query is compiled with.

use tantivy::Searcher;

use crate::{
    catalog::IndexMeta,
    mapping::Mappings,
    search::{nested::Nesting, profile::Clauses, query::Query},
    settings::Limits,
    shard::Shard,
    store::SchemaFields,
};

/// What a query needs to know about the shard it runs on.
pub struct Context<'a> {
    pub mappings: &'a Mappings,
    pub searcher: &'a Searcher,
    pub schema: SchemaFields,
    /// Epoch milliseconds for `now` in date math.
    pub now: i64,
    pub index: &'a str,
    pub uuid: &'a str,
    /// The index's limits on a query's size.
    pub limits: &'a Limits,
    /// With `dfs_query_then_fetch` (ADR 0019): every shard the search runs on, whose term and collection statistics
    /// score text together. Empty: this shard's own statistics, as `query_then_fetch` scores.
    pub peers: &'a [Searcher],
    /// What its `nested` queries run on, and the objects of them.
    pub nesting: Nesting<'a>,
    /// The query of the user's role, when it hides documents. The search has it as a filter; a query that counts how many
    /// it finds must keep to it too.
    pub role: Option<&'a Query>,
    /// The shard's number in its index.
    pub shard: u32,
    /// With `profile`, what times each clause.
    pub profile: Option<&'a Clauses>,
}

impl<'a> Context<'a> {
    /// For a query that runs on `shard` of an index alone, through `searcher`.
    #[must_use]
    pub fn of((meta, shard): (&'a IndexMeta, &Shard), searcher: &'a Searcher, now: i64) -> Self {
        Self {
            mappings: &meta.mappings,
            searcher,
            schema: shard.schema_fields(),
            now,
            index: &meta.name,
            uuid: &meta.uuid,
            limits: &meta.settings.limits,
            peers: &[],
            nesting: Nesting::default(),
            role: meta.role(),
            shard: shard.number(),
            profile: None,
        }
    }
}

impl Context<'_> {
    /// For the query of a role, which reads the fields that the user may not see too.
    pub(crate) fn all_fields(&self) -> Context<'_> {
        Context {
            mappings: self.mappings.all_fields(),
            role: None,
            ..*self
        }
    }

    /// For a query nobody reads the scores of.
    pub(crate) fn unscored(&self) -> Context<'_> {
        Context {
            nesting: self.nesting.unscored(),
            ..*self
        }
    }

    /// For a query whose scores decide what matches, whoever reads them.
    pub(in crate::search) fn scored(&self) -> Context<'_> {
        Context {
            nesting: self.nesting.scored(),
            ..*self
        }
    }

    /// What scores text: this shard, or with `dfs_query_then_fetch` every shard.
    pub(in crate::search) fn weighed_by(&self) -> &[Searcher] {
        if self.peers.is_empty() {
            std::slice::from_ref(self.searcher)
        } else {
            self.peers
        }
    }
}
