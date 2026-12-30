//! `script_score` with a script in painless (ADR 0488): the documents of a query, each with the score that the script gives.

use tantivy::{
    DocId, DocSet, Score, Searcher, SegmentReader, TERMINATED, TantivyError,
    fastfield::AliveBitSet,
    query::{EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::ScriptScore;
use crate::{
    error::IndexError,
    painless::{Definition, For},
    search::{
        bm25::f32_of,
        boolean::lazy::{Judge, Postponed, is_at},
        compile::{self, Compiled, Context},
        describe::java_float,
        query::Query,
        scripted::{OnSegment, Scripted},
        uncreated,
    },
    stop::{self, Pace},
};

/// `query`, which `script` scores, on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a script that cannot be made ready, and those of the query inside.
pub(super) fn compile(
    ctx: &Context<'_>,
    query: &ScriptScore,
    script: &Definition,
) -> Result<Compiled, IndexError> {
    if query.query == Query::MatchNone {
        return compile::compile(&query.query, ctx);
    }
    let shown = script.shown();
    let script = Scripted::on(ctx, script, For::Score).map_err(|why| uncreated::by(ctx, why))?;
    if ctx.nesting.is_unscored() && query.min_score.is_none() {
        return compile::compile(&query.query, ctx);
    }
    let inner = if script.needs_score() {
        compile::compile(&query.query, &ctx.scored())?
    } else {
        compile::compile(&query.query, &ctx.unscored())?
    };
    Ok(Box::new(Scoring {
        query: inner,
        script,
        shown,
        min_score: query.min_score,
        boost: query.boost,
        searcher: ctx.searcher.clone(),
    }))
}

/// A `script_score` on a shard.
struct Scoring {
    query: Compiled,
    script: Scripted,
    /// The script as the request gives it.
    shown: String,
    min_score: Option<f32>,
    boost: f32,
    searcher: Searcher,
}

impl Clone for Scoring {
    fn clone(&self) -> Self {
        Self {
            query: self.query.box_clone(),
            script: self.script.clone(),
            shown: self.shown.clone(),
            searcher: self.searcher.clone(),
            ..*self
        }
    }
}

impl std::fmt::Debug for Scoring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scoring")
            .field("query", &self.query)
            .field("script", &self.script)
            .field("min_score", &self.min_score)
            .finish_non_exhaustive()
    }
}

impl TantivyQuery for Scoring {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        if !scoring.is_scoring_enabled() && self.min_score.is_none() {
            return self.query.weight(scoring);
        }
        // `min_score` needs the scores even when nobody else does.
        let scoring = if self.script.needs_score() {
            EnableScoring::enabled_from_searcher(&self.searcher)
        } else {
            EnableScoring::disabled_from_searcher(&self.searcher)
        };
        Ok(Box::new(ScoringWeight {
            query: self.query.weight(scoring)?,
            of: self.clone(),
        }))
    }
}

struct ScoringWeight {
    query: Box<dyn Weight>,
    of: Scoring,
}

impl ScoringWeight {
    fn segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Scored> {
        Ok(Scored {
            query: self.query.scorer(reader, 1.0)?,
            script: self.of.script.on_documents(reader),
            needs_score: self.of.script.needs_score(),
            min_score: self.of.min_score.unwrap_or_default(),
            boost: self.of.boost * boost,
            alive: reader.alive_bitset().cloned(),
            score: None,
        })
    }
}

impl Weight for ScoringWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let scored = self.segment(reader, boost)?;
        Ok(if self.of.min_score.is_some() {
            Box::new(Postponed::new(scored))
        } else {
            Box::new(scored)
        })
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scored = self.segment(reader, 1.0)?;
        if !is_at(scored.query.as_mut(), doc) {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let (score, own) = scored.explained(doc, true)?;
        let inner = self.query.explain(reader, doc)?;
        let is_own = own.is_some();
        let shown = own.unwrap_or_else(|| {
            let shown = &self.of.shown;
            format!("script score function, computed with script:\"{shown}\"")
        });
        let mut explanation = Explanation::new_with_string(shown, score);
        if scored.needs_score && is_own {
            explanation.add_detail(inner);
        } else if scored.needs_score {
            let mut from = Explanation::new("_score: ", inner.value());
            from.add_detail(inner);
            explanation.add_detail(from);
        }
        let boost = self.of.boost;
        if boost.to_bits() == 1.0_f32.to_bits() {
            return Ok(explanation);
        }
        let mut boosted = Explanation::new("Boosted score, product of:", boost * score);
        boosted.add_const("boost", boost);
        boosted.add_detail(explanation);
        Ok(boosted)
    }
}

/// The matches of a `script_score` in a segment. The script scores only a document that somebody asks the score of, unless
/// it takes a `min_score` to be a match.
struct Scored {
    query: Box<dyn Scorer>,
    script: OnSegment,
    needs_score: bool,
    min_score: f32,
    boost: f32,
    alive: Option<AliveBitSet>,
    /// That of the current document before the boost, once it was needed.
    score: Option<Score>,
}

impl Scored {
    /// The score of `doc`, the current document, before the boost, and how the script explains it if it `is_asked` to.
    fn explained(
        &mut self,
        doc: DocId,
        is_asked: bool,
    ) -> Result<(Score, Option<String>), IndexError> {
        let score = if self.needs_score {
            self.query.score()
        } else {
            0.0
        };
        let (given, explanation) = self.script.explained(doc, score.into(), is_asked)?;
        let score = f32_of(given.as_double().unwrap_or_default());
        if score < 0.0 || score.is_nan() {
            return Err(IndexError::illegal_argument(format!(
                "script_score script returned an invalid score [{}] for doc [{doc}]. Must be a non-negative score!",
                java_float(score)
            )));
        }
        Ok((score, explanation))
    }

    /// The score of `doc`, the current document, before the boost.
    fn of(&mut self, doc: DocId) -> Option<Score> {
        if self.score.is_none() {
            match self.explained(doc, false) {
                Ok((score, _)) => self.score = Some(score),
                Err(error) => stop::fail(error),
            }
        }
        self.score
    }
}

impl DocSet for Scored {
    fn advance(&mut self) -> DocId {
        self.score = None;
        self.query.advance()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.query.doc() < target {
            self.score = None;
            self.query.seek(target);
        }
        self.query.doc()
    }

    fn doc(&self) -> DocId {
        self.query.doc()
    }

    fn size_hint(&self) -> u32 {
        self.query.size_hint()
    }
}

impl Scorer for Scored {
    fn score(&mut self) -> Score {
        // Nobody takes the document any more, but whatever asks may go on to the last one.
        if stop::late() && self.score.is_none() {
            return 0.0;
        }
        let doc = self.query.doc();
        self.of(doc).unwrap_or_default() * self.boost
    }
}

/// With a `min_score`.
impl Judge for Scored {
    fn next_from(&mut self, target: DocId) -> DocId {
        let mut pace = Pace::default();
        let mut doc = DocSet::seek(self, target);
        while doc != TERMINATED && !self.is_match(doc) {
            doc = if pace.late() {
                self.query.seek(TERMINATED)
            } else {
                DocSet::advance(self)
            };
        }
        doc
    }

    fn is_match(&mut self, doc: DocId) -> bool {
        self.score = None;
        let alive = self.alive.as_ref();
        if alive.is_some_and(|alive| alive.is_deleted(doc)) || stop::late() {
            return false;
        }
        is_at(self.query.as_mut(), doc) && self.of(doc).is_some_and(|score| score >= self.min_score)
    }

    fn doc(&self) -> DocId {
        self.query.doc()
    }

    fn score(&mut self) -> Score {
        Scorer::score(self)
    }

    fn size_hint(&self) -> u32 {
        self.query.size_hint()
    }
}
