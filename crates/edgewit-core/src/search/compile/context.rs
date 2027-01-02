//! What a query is compiled with.

use tantivy::{DocAddress, Searcher};

use crate::{
    catalog::IndexMeta,
    mapping::Mappings,
    search::{
        expensive, metadata::Names, nested::Nesting, profile::Clauses, query::Query,
        statistics::Peers,
    },
    settings::{Limits, QueryRules},
    shard::Shard,
    store::SchemaFields,
};

/// The path of no column.
const NOWHERE: &str = "";

/// What a query needs to know about the shard it runs on.
pub struct Context<'a> {
    pub mappings: &'a Mappings,
    pub searcher: &'a Searcher,
    pub schema: SchemaFields,
    /// Epoch milliseconds for `now` in date math.
    pub now: i64,
    pub index: &'a str,
    pub uuid: &'a str,
    /// The names that queries on `_index` find it by.
    pub names: Names<'a>,
    /// The index's limits on a query's size.
    pub limits: &'a Limits,
    /// How the index reads queries.
    pub rules: QueryRules,
    /// With `dfs_query_then_fetch` (ADR 0019, ADR 0213): every shard the search runs on, whose term and collection
    /// statistics score text together. Otherwise this shard's own, as `query_then_fetch` scores.
    pub peers: Peers<'a>,
    /// What its `nested` queries run on, and the objects of them.
    pub nesting: Nesting<'a>,
    /// The query of the user's role, when it hides documents. The search has it as a filter; a query that counts how many
    /// it finds must keep to it too.
    pub role: Option<&'a Query>,
    /// The shard's number in its index.
    pub shard: u32,
    /// With `profile`, what times each clause.
    pub profile: Option<&'a Clauses>,
    /// With `explain`, the document whose score is explained: what says of each clause what it is.
    pub explained: Option<DocAddress>,
    /// `search.allow_expensive_queries`.
    pub allows_expensive: bool,
}

/// The index a query runs on.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub index: &'a str,
    pub uuid: &'a str,
    pub names: Names<'a>,
    pub limits: &'a Limits,
    /// How the index reads queries.
    pub rules: QueryRules,
}

impl<'a> Place<'a> {
    #[must_use]
    pub fn of(meta: &'a IndexMeta) -> Self {
        Self {
            index: &meta.name,
            uuid: &meta.uuid,
            names: Names::of(meta),
            limits: &meta.settings.limits,
            rules: meta.settings.query_rules(),
        }
    }

    /// For a query on `searcher`, whose documents have the fields of `mappings` and are in no shard of the index.
    #[must_use]
    pub fn context(
        self,
        mappings: &'a Mappings,
        (searcher, schema): (&'a Searcher, SchemaFields),
        now: i64,
    ) -> Context<'a> {
        Context {
            mappings,
            searcher,
            schema,
            now,
            index: self.index,
            uuid: self.uuid,
            names: self.names,
            limits: self.limits,
            rules: self.rules,
            peers: Peers::default(),
            nesting: Nesting::default(),
            role: None,
            shard: 0,
            profile: None,
            explained: None,
            allows_expensive: expensive::are_allowed(),
        }
    }
}

impl<'a> Context<'a> {
    #[must_use]
    pub fn place(&self) -> Place<'a> {
        Place {
            index: self.index,
            uuid: self.uuid,
            names: self.names,
            limits: self.limits,
            rules: self.rules,
        }
    }

    /// For a query that runs on `shard` of an index alone, through `searcher`.
    #[must_use]
    pub fn of((meta, shard): (&'a IndexMeta, &Shard), searcher: &'a Searcher, now: i64) -> Self {
        Self {
            mappings: meta.mappings.searched(),
            searcher,
            schema: shard.schema_fields(),
            now,
            index: &meta.name,
            uuid: &meta.uuid,
            names: Names::of(meta),
            limits: &meta.settings.limits,
            rules: meta.settings.query_rules(),
            peers: Peers::default(),
            nesting: Nesting::default(),
            role: meta.role(),
            shard: shard.number(),
            profile: None,
            explained: None,
            allows_expensive: expensive::are_allowed(),
        }
    }
}

impl Context<'_> {
    /// `path` when what the query runs on has values of the field there. A document has none of a field in its `nested`
    /// objects, though its column does: then a path where no column is.
    #[must_use]
    pub fn column<'p>(&self, path: &'p str) -> &'p str {
        if self.nesting.is_on_documents() && !self.mappings.holds("", path) {
            NOWHERE
        } else {
            path
        }
    }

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
}
