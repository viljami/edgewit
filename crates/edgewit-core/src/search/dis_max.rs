//! Lucene's `DisjunctionMaxQuery`, as `multi_match` combines its fields (ADR 0011): a document scores its best
//! clause's score plus `tie_breaker` times the others', summed in `f64` and rounded to `f32` as Lucene does.

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    bm25::f32_of,
    boolean::align,
    compile::{Compiled, Context},
    describe::java_float,
    explain::boosted,
    query::{self, Query as Parsed, float, object, unsupported},
    uncreated,
};
use crate::stop::Pace;
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// Parses `{"dis_max": {"queries": [{…}, {…}], "tie_breaker": 0.7}}`.
/// <https://docs.opensearch.org/3.10/query-dsl/compound/disjunction-max/>
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or no queries, `number_format_exception` for a number that
/// is none, and those of the queries.
pub fn parse(body: &Node) -> Result<Parsed, IndexError> {
    const NAME: &str = "dis_max";
    let (mut queries, mut tie_breaker, mut boost) = (Vec::new(), 0.0, 1.0);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "queries" => {
                let items = match &param.value.kind {
                    Kind::String(_) | Kind::Number(_) | Kind::Bool(_) => {
                        return Err(unsupported(NAME, param));
                    }
                    Kind::Array(items) => items.as_slice(),
                    _ => std::slice::from_ref(&param.value),
                };
                if items.is_empty() {
                    return Err(query::malformed(param.value.end));
                }
                for (at, item) in items.iter().enumerate() {
                    if at == 0 && matches!(item.kind, Kind::Array(_)) {
                        return Err(query::malformed(item.pos));
                    }
                    queries.push(query::parse(item)?);
                }
            }
            "tie_breaker" => tie_breaker = float(NAME, param)?,
            "boost" => boost = query::boost(NAME, &param.value)?,
            "_name" => {}
            _ => return Err(unsupported(NAME, param)),
        }
    }
    if queries.is_empty() {
        return Err(IndexError::parsing(
            format!("[{NAME}] requires 'queries' field with at least one clause"),
            body.end,
        ));
    }
    Ok(Parsed::DisMax {
        queries,
        tie_breaker,
        boost,
    })
}

/// `queries` on a shard, combined by their best score.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a `tie_breaker` outside 0 to 1, and those of `queries`.
pub fn compile(
    ctx: &Context<'_>,
    queries: &[Parsed],
    tie_breaker: f32,
    boost: f32,
) -> Result<Compiled, IndexError> {
    if !(0.0..=1.0).contains(&tie_breaker) {
        return Err(uncreated::refused(
            ctx,
            "tieBreakerMultiplier must be in [0, 1]".to_owned(),
        ));
    }
    Ok(Box::new(DisMax {
        queries: queries
            .iter()
            .map(|query| super::compile::compile(query, ctx))
            .collect::<Result<_, _>>()?,
        tie_breaker,
        boost,
    }))
}

/// Documents matching any of `queries`, scored by the best of them.
pub struct DisMax {
    pub queries: Vec<Compiled>,
    pub tie_breaker: f32,
    pub boost: f32,
}

impl Clone for DisMax {
    fn clone(&self) -> Self {
        Self {
            queries: self.queries.iter().map(|query| query.box_clone()).collect(),
            tie_breaker: self.tie_breaker,
            boost: self.boost,
        }
    }
}

impl std::fmt::Debug for DisMax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DisMax")
            .field("queries", &self.queries.len())
            .field("tie_breaker", &self.tie_breaker)
            .field("boost", &self.boost)
            .finish()
    }
}

impl Query for DisMax {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(DisMaxWeight {
            weights: self
                .queries
                .iter()
                .map(|query| query.weight(scoring))
                .collect::<tantivy::Result<_>>()?,
            tie_breaker: self.tie_breaker,
            boost: self.boost,
        }))
    }
}

struct DisMaxWeight {
    weights: Vec<Box<dyn Weight>>,
    tie_breaker: f32,
    boost: f32,
}

impl DisMaxWeight {
    fn segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Best> {
        let boost = boost * self.boost;
        let clauses = self
            .weights
            .iter()
            .map(|weight| weight.scorer(reader, boost));
        let clauses = clauses.collect::<tantivy::Result<Vec<_>>>()?;
        Ok(Best {
            doc: first(&clauses),
            clauses,
            tie_breaker: f64::from(self.tie_breaker),
        })
    }
}

/// The documents of any of `clauses` in a segment. A clause scores a document only when somebody asks, as in Lucene.
struct Best {
    clauses: Vec<Box<dyn Scorer>>,
    tie_breaker: f64,
    doc: DocId,
}

/// The first document that a clause stands on.
fn first(clauses: &[Box<dyn Scorer>]) -> DocId {
    let docs = clauses.iter().map(DocSet::doc);
    docs.min().unwrap_or(TERMINATED)
}

impl DocSet for Best {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        for clause in &mut self.clauses {
            if clause.doc() == self.doc {
                clause.advance();
            }
        }
        self.doc = first(&self.clauses);
        self.doc
    }

    fn seek(&mut self, target: DocId) -> DocId {
        for clause in &mut self.clauses {
            align(clause.as_mut(), target);
        }
        self.doc = first(&self.clauses);
        self.doc
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        let sizes = self.clauses.iter().map(DocSet::size_hint);
        sizes.max().unwrap_or(0)
    }
}

impl Scorer for Best {
    /// The best score and the sum of the others, as Lucene's `DisjunctionMaxScorer`.
    fn score(&mut self) -> Score {
        let doc = self.doc;
        let met = self.clauses.iter_mut().filter(|clause| clause.doc() == doc);
        best(met.map(Scorer::score), self.tie_breaker)
    }
}

/// The best of `scores`, and `tie_breaker` times each of the others.
pub fn best(scores: impl Iterator<Item = Score>, tie_breaker: f64) -> Score {
    let (mut max, mut others) = (0.0, 0.0);
    for score in scores {
        if score >= max {
            others += f64::from(max);
            max = score;
        } else {
            others += f64::from(score);
        }
    }
    combine(max, others, tie_breaker)
}

/// `(float) (max + others * tieBreaker)`.
fn combine(max: Score, others: f64, tie_breaker: f64) -> Score {
    f32_of(f64::from(max) + others * tie_breaker)
}

impl Weight for DisMaxWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.segment(reader, boost)?))
    }

    /// When only one clause matches anything in the segment, as when `multi_match` names a keyword field the text
    /// never equals, a document's score is that clause's alone (`max + 0 * tie_breaker`), so the clause skips what
    /// cannot beat `threshold` itself instead of every match being scored and merged.
    fn for_each_pruning(
        &self,
        threshold: Score,
        reader: &SegmentReader,
        callback: &mut dyn FnMut(DocId, Score) -> Score,
    ) -> tantivy::Result<()> {
        let mut live = Vec::with_capacity(self.weights.len());
        for weight in &self.weights {
            // The boost may decide what matches: a `function_score` in a clause may have a `min_score`.
            if weight.scorer(reader, self.boost)?.doc() != TERMINATED {
                live.push(weight);
            }
        }
        // A clause cannot prune with a boost that is not its own.
        if let [only] = live.as_slice()
            && self.boost.to_bits() == 1.0_f32.to_bits()
        {
            return only.for_each_pruning(threshold, reader, callback);
        }
        if live.is_empty() {
            return Ok(());
        }
        let mut scorer = self.segment(reader, 1.0)?;
        let mut threshold = threshold;
        let mut pace = Pace::default();
        let mut doc = scorer.doc();
        while doc != TERMINATED {
            let score = scorer.score();
            if score > threshold {
                threshold = callback(doc, score);
            }
            if pace.late() {
                break;
            }
            doc = scorer.advance();
        }
        Ok(())
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.segment(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let description = if self.tie_breaker == 0.0 {
            "max of:".to_owned()
        } else {
            format!("max plus {} times others of:", java_float(self.tie_breaker))
        };
        let mut best = Explanation::new_with_string(description, scorer.score());
        for weight in &self.weights {
            if let Ok(explained) = weight.explain(reader, doc) {
                best.add_detail(explained);
            }
        }
        Ok(boosted::explained(best, self.boost))
    }
}

#[cfg(test)]
mod tests;
