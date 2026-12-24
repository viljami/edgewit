//! `function_score` (ADR 0146): the matches of a query, their scores changed by weights, numbers of the document, its
//! distance from an origin, or chance.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/function-score/>

pub use parse::parse;

use super::{
    compile::{self, Compiled, Context},
    query::Query,
};
use crate::error::IndexError;
use leaf::Source;
use scorer::{Rescored, Weighted};

pub const NAME: &str = "function_score";

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionScore {
    pub query: Query,
    pub functions: Vec<Function>,
    pub score_mode: ScoreMode,
    pub boost_mode: BoostMode,
    pub max_boost: f32,
    pub min_score: Option<f32>,
    pub boost: f32,
}

/// One of the functions, for the documents its `filter` matches.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub filter: Option<Query>,
    pub rule: Rule,
    pub weight: Option<f32>,
    pub name: Option<String>,
}

/// What a function gives a document, before its weight.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    One,
    FieldValue(field_value::FieldValue),
    Random(random::Random),
    Decay(decay::Decay),
}

/// How the functions of a document make one factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreMode {
    Multiply,
    Sum,
    Avg,
    First,
    Max,
    Min,
}

/// How the query's score and the factor make the document's score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoostMode {
    Multiply,
    Replace,
    Sum,
    Avg,
    Max,
    Min,
}

impl FunctionScore {
    /// The queries in it: the one it scores and its filters.
    pub fn queries(&self) -> impl Iterator<Item = &Query> {
        let filters = self.functions.iter().filter_map(|f| f.filter.as_ref());
        std::iter::once(&self.query).chain(filters)
    }

    /// The fields its functions read.
    pub fn fields(&self) -> impl Iterator<Item = &str> {
        self.functions
            .iter()
            .filter_map(|function| match &function.rule {
                Rule::One => None,
                Rule::FieldValue(value) => Some(value.field.as_str()),
                Rule::Random(random) => random.field.as_deref(),
                Rule::Decay(decay) => Some(decay.field.as_str()),
            })
    }
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field a function cannot read, `parsing_exception` or `parse_exception` for
/// a decay function that does not fit its field, and those of the queries.
pub fn compile(ctx: &Context<'_>, query: &FunctionScore) -> Result<Compiled, IndexError> {
    let mut functions = Vec::new();
    for function in &query.functions {
        let source = match &function.rule {
            Rule::One => Source::One,
            Rule::FieldValue(value) => Source::FieldValue(value.on(ctx)?),
            Rule::Random(random) => Source::Random(random.on(ctx)?),
            Rule::Decay(decay) => Source::Decay(decay.on(ctx)?),
        };
        // OpenSearch takes a filter that matches everything for none.
        let filter = function
            .filter
            .as_ref()
            .filter(|filter| !matches!(filter, Query::MatchAll { .. }));
        let shown = filter.map(|filter| super::describe::describe(filter, ctx.mappings));
        functions.push(Weighted {
            filter: filter
                .map(|filter| compile::compile(filter, &ctx.unscored()))
                .transpose()?,
            shown: shown.unwrap_or_default(),
            source,
            weight: function.weight,
            name: function.name.clone(),
        });
    }
    let single = matches!(functions.as_slice(), [one] if one.filter.is_none());
    let inner = if query.min_score.is_some() {
        compile::compile(&query.query, &ctx.scored())?
    } else {
        compile::compile(&query.query, ctx)?
    };
    Ok(Box::new(Rescored {
        query: inner,
        functions,
        score_mode: if single {
            ScoreMode::First
        } else {
            query.score_mode
        },
        boost_mode: query.boost_mode,
        max_boost: query.max_boost,
        min_score: query.min_score,
        boost: query.boost,
        is_filter: ctx.nesting.is_unscored(),
        searcher: ctx.searcher.clone(),
    }))
}

mod decay;
mod field_value;
pub(super) mod leaf;
mod parse;
mod random;
mod scorer;
#[cfg(test)]
mod tests;
