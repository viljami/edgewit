//! A `function_score` as a tantivy query: OpenSearch's `FunctionScoreQuery`, its sums in `f64` and its scores in `f32`.

use tantivy::{
    DocId, DocSet, Score, Searcher, SegmentReader, TERMINATED, TantivyError,
    fastfield::AliveBitSet,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    BoostMode, Modes, ScoreMode,
    leaf::{Leaf, Source},
};
use crate::{
    error::{ErrorKind, IndexError},
    search::{bm25::f32_of, boolean::lazy::is_at, compile::Compiled, describe::java_float},
    stop::{self, Pace},
};

/// A function of a `function_score` on a shard.
pub struct Weighted {
    pub filter: Option<Compiled>,
    /// The filter as Lucene shows it.
    pub shown: String,
    pub source: Source,
    pub weight: Option<f32>,
    pub name: Option<String>,
}

impl Clone for Weighted {
    fn clone(&self) -> Self {
        Self {
            filter: self.filter.as_ref().map(|filter| filter.box_clone()),
            shown: self.shown.clone(),
            source: self.source.clone(),
            weight: self.weight,
            name: self.name.clone(),
        }
    }
}

/// A `function_score` on a shard.
pub struct Rescored {
    pub query: Compiled,
    pub functions: Vec<Weighted>,
    pub modes: Modes,
    pub min_score: Option<f32>,
    pub boost: f32,
    /// Whether it stands where scores do not count.
    pub is_filter: bool,
    pub searcher: Searcher,
}

impl Clone for Rescored {
    fn clone(&self) -> Self {
        Self {
            query: self.query.box_clone(),
            functions: self.functions.clone(),
            searcher: self.searcher.clone(),
            ..*self
        }
    }
}

impl std::fmt::Debug for Rescored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rescored")
            .field("query", &self.query)
            .field("functions", &self.functions.len())
            .field("min_score", &self.min_score)
            .finish_non_exhaustive()
    }
}

impl Query for Rescored {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        if !scoring.is_scoring_enabled() && self.min_score.is_none() {
            return self.query.weight(scoring);
        }
        let is_filter = self.is_filter || !scoring.is_scoring_enabled();
        // `min_score` needs the scores even when nobody else does.
        let scoring = EnableScoring::enabled_from_searcher(&self.searcher);
        let filters = self.functions.iter().map(|function| {
            let filter = function.filter.as_ref();
            filter.map(|filter| filter.weight(scoring)).transpose()
        });
        Ok(Box::new(RescoredWeight {
            query: self.query.weight(scoring)?,
            filters: filters.collect::<tantivy::Result<_>>()?,
            rescored: self.clone(),
            is_filter,
        }))
    }
}

struct RescoredWeight {
    query: Box<dyn Weight>,
    /// The filter of each function.
    filters: Vec<Option<Box<dyn Weight>>>,
    rescored: Rescored,
    /// Whether nobody asks for the scores.
    is_filter: bool,
}

/// A function on a segment, with the documents of its filter.
struct Function {
    filter: Option<Box<dyn Scorer>>,
    leaf: Leaf,
    weight: Option<f32>,
}

impl Function {
    fn takes(&mut self, doc: DocId) -> bool {
        let filter = self.filter.as_mut();
        filter.is_none_or(|filter| is_at(filter.as_mut(), doc))
    }

    fn weight(&self) -> f64 {
        f64::from(self.weight.unwrap_or(1.0))
    }

    fn score(&self, doc: DocId, score: Score) -> tantivy::Result<f64> {
        Ok(self.leaf.score(doc, score)? * self.weight())
    }
}

impl RescoredWeight {
    fn functions(&self, reader: &SegmentReader) -> tantivy::Result<Vec<Function>> {
        let functions = self.rescored.functions.iter().zip(&self.filters);
        functions
            .map(|(function, filter)| {
                Ok(Function {
                    filter: filter
                        .as_ref()
                        .map(|filter| filter.scorer(reader, 1.0))
                        .transpose()?,
                    leaf: function.source.on_documents(reader)?,
                    weight: function.weight,
                })
            })
            .collect()
    }

    fn segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Rescoring> {
        let rescored = &self.rescored;
        let mut found = Rescoring {
            query: self.query.scorer(reader, boost * rescored.boost)?,
            functions: self.functions(reader)?,
            modes: rescored.modes,
            min_score: rescored.min_score,
            is_filter: self.is_filter,
            alive: reader.alive_bitset().cloned(),
            score: None,
        };
        found.settle();
        Ok(found)
    }
}

/// The matches of a `function_score` in a segment. Only a document that somebody asks the score of gets one, as in Lucene:
/// a function may refuse a document that another clause leaves out.
struct Rescoring {
    query: Box<dyn Scorer>,
    functions: Vec<Function>,
    modes: Modes,
    min_score: Option<f32>,
    /// Whether nobody asks for the scores.
    is_filter: bool,
    alive: Option<AliveBitSet>,
    /// That of the current document, once it was needed.
    score: Option<Result<Score, IndexError>>,
}

impl Rescoring {
    /// Goes on from the current document of the query to the first that is a match.
    fn settle(&mut self) -> DocId {
        let mut pace = Pace::default();
        loop {
            self.score = None;
            let doc = self.query.doc();
            if doc == TERMINATED || self.is_match(doc) {
                return doc;
            }
            if pace.late() {
                return self.query.seek(TERMINATED);
            }
            self.query.advance();
        }
    }

    fn is_match(&mut self, doc: DocId) -> bool {
        if self
            .alive
            .as_ref()
            .is_some_and(|alive| alive.is_deleted(doc))
        {
            return false;
        }
        let Some(least) = self.min_score else {
            return true;
        };
        match self.scored(doc) {
            Ok(score) => score >= least,
            // It counts only if the document is asked for.
            Err(_) if !self.is_filter => true,
            Err(error) => {
                stop::fail(error);
                false
            }
        }
    }

    /// The score of `doc`, the current document.
    fn scored(&mut self, doc: DocId) -> Result<Score, IndexError> {
        if let Some(score) = &self.score {
            return score.clone();
        }
        let score = self.join(doc);
        self.score = Some(score.clone());
        score
    }

    fn join(&mut self, doc: DocId) -> Result<Score, IndexError> {
        let score = self.query.score();
        if self.functions.is_empty() {
            return Ok(score);
        }
        let taken = taken(&mut self.functions, doc, score);
        self.modes.join(score, taken, doc)
    }
}

/// What those of `functions` that take `doc`, which has `score` without them, give it, each with its weight.
fn taken(
    functions: &mut [Function],
    doc: DocId,
    score: Score,
) -> impl Iterator<Item = tantivy::Result<(f64, f64)>> {
    let functions = functions.iter_mut();
    let taken = functions.filter_map(move |function| function.takes(doc).then_some(function));
    taken.map(move |function| Ok((function.score(doc, score)?, function.weight())))
}

impl Modes {
    /// The score of `doc` from the query's and those of the functions that take it, each with its weight.
    ///
    /// # Errors
    ///
    /// Those of the functions, and OpenSearch's `exception` for a negative score.
    pub fn join(
        self,
        score: Score,
        functions: impl Iterator<Item = tantivy::Result<(f64, f64)>>,
        doc: DocId,
    ) -> Result<Score, IndexError> {
        let factor = self.score.join(functions);
        let factor = factor.map_err(|err| IndexError::from(std::io::Error::other(err)))?;
        let joined = self.boost.join(score, factor, self.max_boost);
        if joined < 0.0 || joined.is_nan() {
            return Err(IndexError::of(
                ErrorKind::Exception,
                format!(
                    "function score query returned an invalid score: {} for doc: {doc}",
                    java_float(joined)
                ),
            ));
        }
        Ok(joined)
    }
}

impl DocSet for Rescoring {
    fn advance(&mut self) -> DocId {
        self.query.advance();
        self.settle()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc() >= target {
            return self.doc();
        }
        self.query.seek(target);
        self.settle()
    }

    fn doc(&self) -> DocId {
        self.query.doc()
    }

    fn size_hint(&self) -> u32 {
        self.query.size_hint()
    }
}

impl Scorer for Rescoring {
    fn score(&mut self) -> Score {
        // Nobody takes the document any more, but whatever asks may go on to the last one, and a script takes its time.
        if stop::late() && self.score.is_none() {
            return 0.0;
        }
        let doc = self.query.doc();
        self.scored(doc).unwrap_or_else(|error| {
            stop::fail(error);
            0.0
        })
    }
}

impl ScoreMode {
    /// The factor that the scores of `functions` make, each with its weight: 1 without any.
    fn join(
        self,
        functions: impl Iterator<Item = tantivy::Result<(f64, f64)>>,
    ) -> tantivy::Result<f64> {
        let mut joined: Option<f64> = None;
        let mut weights = 0.0;
        for function in functions {
            let (score, weight) = function?;
            weights += weight;
            joined = Some(match (self, joined) {
                (Self::First, _) => return Ok(score),
                (_, None) => score,
                (Self::Multiply, Some(before)) => before * score,
                (Self::Sum | Self::Avg, Some(before)) => before + score,
                (Self::Max, Some(before)) => before.max(score),
                (Self::Min, Some(before)) => before.min(score),
            });
        }
        let Some(joined) = joined else {
            return Ok(1.0);
        };
        Ok(match self {
            Self::Sum | Self::Avg if weights == 0.0 => 1.0,
            Self::Avg => joined / weights,
            _ => joined,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Multiply => "multiply",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::First => "first",
            Self::Max => "max",
            Self::Min => "min",
        }
    }
}

impl BoostMode {
    /// The score of a document from the query's `score` and the functions' `factor`.
    fn join(self, score: Score, factor: f64, max_boost: f32) -> Score {
        if factor.is_nan() {
            return Score::NAN;
        }
        let (score, factor) = (f64::from(score), factor.min(f64::from(max_boost)));
        f32_of(match self {
            Self::Multiply => score * factor,
            Self::Replace => factor,
            Self::Sum => score + factor,
            Self::Avg => f64::midpoint(factor, score),
            Self::Max => score.max(factor),
            Self::Min => score.min(factor),
        })
    }

    /// How `_explain` names what [`Self::join`] does.
    fn shown(self) -> &'static str {
        match self {
            Self::Multiply => "function score, product of:",
            Self::Replace => "min of:",
            Self::Sum => "sum of",
            Self::Avg => "avg of",
            Self::Max => "max of:",
            Self::Min => "min of",
        }
    }
}

impl Weight for RescoredWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.segment(reader, boost)?))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.segment(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let score = scorer
            .scored(doc)
            .inspect_err(|error| stop::fail(error.clone()))?;
        let query = self.query.explain(reader, doc)?;
        if self.rescored.functions.is_empty() {
            return Ok(query);
        }
        let mut functions = self.functions(reader)?;
        let taken = taken(&mut functions, doc, query.value());
        let factor = f32_of(self.rescored.modes.score.join(taken)?);
        let factor = self.explain_factor(self.functions(reader)?, (doc, &query), factor)?;
        let max_boost = self.rescored.modes.max_boost;
        let mut least = Explanation::new("min of:", factor.value().min(max_boost));
        least.add_detail(factor);
        least.add_const("maxBoost", max_boost);
        if self.rescored.modes.boost == BoostMode::Replace {
            return Ok(least);
        }
        let mut joined = Explanation::new(self.rescored.modes.boost.shown(), score);
        joined.add_detail(query);
        joined.add_detail(least);
        Ok(joined)
    }
}

impl RescoredWeight {
    /// The functions that take `doc`, which give it `factor`, and its score without them.
    fn explain_factor(
        &self,
        functions: Vec<Function>,
        (doc, query): (DocId, &Explanation),
        factor: Score,
    ) -> tantivy::Result<Explanation> {
        let mut shown = Vec::new();
        for (mut function, given) in functions.into_iter().zip(&self.rescored.functions) {
            if !function.takes(doc) {
                continue;
            }
            let mut explained = function.leaf.explain(doc, query, given.name.as_deref())?;
            if let Some(weight) = function.weight {
                let mut product = Explanation::new("product of:", explained.value() * weight);
                product.add_detail(explained);
                product.add_const("weight", weight);
                explained = product;
            }
            if given.filter.is_some() {
                let mut product =
                    Explanation::new("function score, product of:", explained.value());
                product.add_detail(Explanation::new_with_string(
                    format!("match filter: {}", given.shown),
                    1.0,
                ));
                product.add_detail(explained);
                explained = product;
            }
            shown.push(explained);
        }
        let single = matches!(self.filters.as_slice(), [None]);
        if single && shown.len() == 1 {
            return Ok(shown.remove(0));
        }
        if shown.is_empty() {
            return Ok(Explanation::new("No function matched", 1.0));
        }
        let mut all = Explanation::new_with_string(
            format!(
                "function score, score mode [{}]",
                self.rescored.modes.score.name()
            ),
            factor,
        );
        for explained in shown {
            all.add_detail(explained);
        }
        Ok(all)
    }
}
