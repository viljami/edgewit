//! The clauses of a query, each timed.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use serde_json::Value;

use super::timed::{CREATE_WEIGHT, Spent, Timed, WORK};
use crate::{
    error::IndexError,
    mapping::Mappings,
    search::{
        compile::{self, Compiled, Context},
        describe::describe,
        query::Query,
        term_pattern::Kind,
    },
};

/// Lucene skips with these what cannot be among the best hits. Edgewit's clauses do that inside `next_doc`.
const NEVER: [&str; 4] = [
    "match",
    "shallow_advance",
    "compute_max_score",
    "set_min_competitive_score",
];

/// The clauses compiled so far.
#[derive(Default)]
pub struct Clauses(Mutex<Tree>);

#[derive(Default)]
struct Tree {
    clauses: Vec<Clause>,
    /// Those being compiled, from the outermost.
    open: Vec<usize>,
}

struct Clause {
    kind: &'static str,
    description: String,
    /// The one it is in.
    outer: Option<usize>,
    spent: Spent,
}

impl Clauses {
    fn tree(&self) -> MutexGuard<'_, Tree> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `query` compiled so that it times itself.
    ///
    /// # Errors
    ///
    /// Those of the query.
    pub fn compile(&self, query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
        let Some((clause, spent)) = self.open(query, ctx) else {
            return compile::untimed(query, ctx);
        };
        let started = Instant::now();
        let compiled = compile::untimed(query, ctx);
        spent.add(CREATE_WEIGHT, started.elapsed(), 0);
        self.tree().open.retain(|open| *open != clause);
        let query = compiled?;
        Ok(Box::new(Timed { query, spent }))
    }

    /// The clause `query` is; `None` for one that only stands for another, which reads the same or is still to come.
    fn open(&self, query: &Query, ctx: &Context<'_>) -> Option<(usize, Spent)> {
        if matches!(
            query,
            Query::QueryString(_) | Query::AllFields(_) | Query::Outside(_) | Query::CommonTerms(_)
        ) {
            return None;
        }
        let description = describe(query, ctx.mappings);
        let mut tree = self.tree();
        let outer = tree.open.last().copied();
        if outer.is_some_and(|outer| tree.clauses[outer].description == description) {
            return None;
        }
        // The objects of a `nested` query are read some at a time, and each time its query is compiled for them.
        let known = tree
            .clauses
            .iter()
            .position(|clause| clause.outer == outer && clause.description == description);
        let clause = known.unwrap_or_else(|| {
            tree.clauses.push(Clause {
                kind: kind(query, &description),
                description,
                outer,
                spent: Spent::default(),
            });
            tree.clauses.len() - 1
        });
        tree.open.push(clause);
        Some((clause, Arc::clone(&tree.clauses[clause].spent)))
    }

    /// The outermost clauses with their children, as OpenSearch shows them.
    #[must_use]
    pub fn shown(&self) -> Vec<Value> {
        self.tree().inside(None)
    }
}

impl Tree {
    fn inside(&self, outer: Option<usize>) -> Vec<Value> {
        let clauses = self.clauses.iter().enumerate();
        let clauses = clauses.filter(|(_, clause)| clause.outer == outer);
        let shown = clauses.map(|(place, clause)| {
            let name = (clause.kind, clause.description.as_str());
            let mut shown = clause.spent.shown(name, WORK, &NEVER);
            let children = self.inside(Some(place));
            if !children.is_empty() {
                shown.insert("children".to_owned(), children.into());
            }
            Value::Object(shown)
        });
        shown.collect()
    }
}

/// What Lucene calls `query` on an index with `mappings`, whatever its boost is.
#[must_use]
pub fn class(query: &Query, mappings: &Mappings) -> &'static str {
    match kind(query, &describe(query, mappings)) {
        "BoostQuery" => kind(query, ""),
        class => class,
    }
}

/// Lucene's name for what `query`, shown as `description`, becomes in OpenSearch.
fn kind(query: &Query, description: &str) -> &'static str {
    let outermost = [
        ("ApproximateScoreQuery(", "ApproximateScoreQuery"),
        ("ConstantScore(", "ConstantScoreQuery"),
        ("IndexOrDocValuesQuery(", "IndexOrDocValuesQuery"),
        ("MatchNoDocsQuery(", "MatchNoDocsQuery"),
    ];
    let named = outermost
        .iter()
        .find(|(start, _)| description.starts_with(start));
    if let Some((_, kind)) = named {
        return kind;
    }
    let boost = description.rsplit_once(")^").map(|(_, boost)| boost);
    if description.starts_with('(') && boost.is_some_and(|boost| boost.parse::<f32>().is_ok()) {
        return "BoostQuery";
    }
    match query {
        Query::MatchAll { .. } => "MatchAllDocsQuery",
        Query::Term { .. } | Query::Showing(_) => "TermQuery",
        Query::Match(_) if !description.contains(' ') => "TermQuery",
        Query::Range(_) => "TermRangeQuery",
        Query::Terms { .. } | Query::Ids { .. } => "TermInSetQuery",
        Query::InBitmap(_) => "IndexOrDocValuesQuery",
        Query::TermsSet(_) => "CoveringQuery",
        Query::Exists { .. } | Query::ConstantScore { .. } => "ConstantScoreQuery",
        Query::Bool(_)
        | Query::NeuralSparse(_)
        | Query::Match(_)
        | Query::ParentId(_)
        | Query::CombinedFields(_)
        | Query::CommonTerms(_)
        | Query::MoreLikeThis(_) => "BooleanQuery",
        Query::MatchPhrase(_) => "PhraseQuery",
        Query::PhrasePrefix(_) => "MultiPhrasePrefixQuery",
        Query::DisMax { .. } | Query::MultiMatch(_) => "DisjunctionMaxQuery",
        Query::CombinedWord(_) => "CombinedFieldQuery",
        Query::Blended(_) => "BlendedTermQuery",
        Query::MatchNone | Query::Refused(_) => "MatchNoDocsQuery",
        Query::Boosting(_) | Query::FunctionScore(_) => "FunctionScoreQuery",
        Query::Places(_) | Query::Intervals(_) => "IntervalQuery",
        Query::Spans(_) | Query::Span(_) => "SpanQuery",
        Query::TermPattern(query) => match query.kind {
            Kind::Term => "AutomatonQuery",
            Kind::Prefix => "PrefixQuery",
            Kind::Wildcard => "WildcardQuery",
            Kind::Regexp(_) => "RegexpQuery",
        },
        Query::Fuzzy(_) => "FuzzyQuery",
        Query::Nested(_) => "OpenSearchToParentBlockJoinQuery",
        Query::RankFeature(_) => "FeatureQuery",
        Query::DistanceFeature(_) => "DistanceFeatureQuery",
        Query::Percolate(_) => "PercolateQuery",
        Query::Related(_) => "LateParsingQuery",
        Query::Knn(_) => "KNNQuery",
        Query::Script(_) => "ScriptQuery",
        Query::ScriptScore(_) => "ScriptScoreQuery",
        Query::Ltr(query) => query.class(),
        Query::Geo { .. } => "GeoQuery",
        Query::Shape(_) => "LatLonShapeQuery",
        Query::QueryString(_) => "QueryStringQuery",
        Query::AllFields(query) | Query::Outside(query) => kind(query, description),
    }
}
