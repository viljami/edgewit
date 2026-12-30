//! `function_score` (ADR 0146): the matches of a query, their scores changed by weights, numbers of the document, its
//! distance from an origin, or chance.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/function-score/>

pub use parse::parse;
pub(super) use random::{mix, share};

use super::{
    compile::{self, Compiled, Context},
    query::Query,
    scripted::Scripted,
    uncreated,
};
use crate::{
    error::IndexError,
    painless::{Definition, For},
};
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
    /// The number that a script gives (ADR 0488).
    Script(Definition),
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
    /// Whether scripts give any of the scores.
    #[must_use]
    pub fn has_scripts(&self) -> bool {
        let mut functions = self.functions.iter();
        functions.any(|function| matches!(function.rule, Rule::Script(_)))
    }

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
                Rule::One | Rule::Script(_) => None,
                Rule::FieldValue(value) => Some(value.field.as_str()),
                Rule::Random(random) => random.field.as_deref(),
                Rule::Decay(decay) => Some(decay.field.as_str()),
            })
    }
}

/// How the scores of functions and of a query make one.
#[derive(Debug, Clone, Copy)]
pub struct Modes {
    score: ScoreMode,
    boost: BoostMode,
    max_boost: f32,
}

impl Function {
    /// Its filter; OpenSearch takes one that matches everything for none.
    #[must_use]
    pub fn filter(&self) -> Option<&Query> {
        let filter = self.filter.as_ref();
        filter.filter(|filter| !matches!(filter, Query::MatchAll { .. }))
    }
}

impl FunctionScore {
    #[must_use]
    pub fn modes(&self) -> Modes {
        let is_single = matches!(self.functions.as_slice(), [one] if one.filter().is_none());
        Modes {
            score: if is_single {
                ScoreMode::First
            } else {
                self.score_mode
            },
            boost: self.boost_mode,
            max_boost: self.max_boost,
        }
    }
}

impl Rule {
    /// The function on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// Those of [`compile`] for a function.
    pub fn on(&self, ctx: &Context<'_>) -> Result<Source, IndexError> {
        Ok(match self {
            Self::One => Source::One,
            Self::FieldValue(value) => Source::FieldValue(value.on(ctx)?),
            Self::Random(random) => Source::Random(random.on(ctx)?),
            Self::Decay(decay) => Source::Decay(decay.on(ctx)?),
            Self::Script(script) => {
                let ready = Scripted::on(ctx, script, For::Score);
                let ready = ready.map_err(|why| {
                    uncreated::because(ctx, "script_score: the script could not be loaded", why)
                })?;
                Source::Script(ready, script.shown())
            }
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
        let source = function.rule.on(ctx)?;
        let filter = function.filter();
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
    let inner = if query.min_score.is_some() {
        compile::compile(&query.query, &ctx.scored())?
    } else {
        compile::compile(&query.query, ctx)?
    };
    Ok(Box::new(Rescored {
        query: inner,
        functions,
        modes: query.modes(),
        min_score: query.min_score,
        boost: query.boost,
        is_filter: ctx.nesting.is_unscored(),
        searcher: ctx.searcher.clone(),
    }))
}

pub(crate) mod decay;
mod field_value;
pub(super) mod leaf;
mod parse;
mod random;
mod scorer;
#[cfg(test)]
mod tests;
