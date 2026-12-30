//! `boosting`: the matches of `positive`, those that `negative` matches too scored `negative_boost` times as high.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/boosting/>

use tantivy::{
    DocId, DocSet, Score, SegmentReader,
    query::{EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::{
    bm25::f32_of,
    boolean::{align, lazy::is_at},
    compile::{self, Compiled, Context},
    query::{self, Query, float, object, unsupported},
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Boosting {
    pub positive: Query,
    pub negative: Query,
    pub negative_boost: f32,
    pub boost: f32,
}

/// Parses `{"boosting": {"positive": {…}, "negative": {…}, "negative_boost": 0.5}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing one, `number_format_exception` for a number
/// that is none, and those of the queries.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    const NAME: &str = "boosting";
    let (mut positive, mut negative, mut negative_boost, mut boost) = (None, None, -1.0, 1.0);
    for param in object(NAME, body)? {
        if param.value.kind == Kind::Null {
            continue;
        }
        match param.name.as_str() {
            "positive" => positive = clause(param)?,
            "negative" => negative = clause(param)?,
            "negative_boost" => negative_boost = float(NAME, param)?,
            "boost" => boost = query::boost(NAME, &param.value)?,
            "_name" => {}
            _ => return Err(unsupported(NAME, param)),
        }
    }
    let missing = |what: &str| {
        IndexError::parsing(
            format!("[{NAME}] query requires '{what} to be set'"),
            body.end,
        )
    };
    let positive = positive.ok_or_else(|| missing("positive' query"))?;
    let negative = negative.ok_or_else(|| missing("negative' query"))?;
    if negative_boost < 0.0 {
        return Err(IndexError::parsing(
            format!("[{NAME}] query requires 'negative_boost' to be set to be a positive value'"),
            body.end,
        ));
    }
    Ok(Query::Boosting(Box::new(Boosting {
        positive,
        negative,
        negative_boost,
        boost,
    })))
}

/// The query, or the last of a list, that `param` is.
fn clause(param: &Field) -> Result<Option<Query>, IndexError> {
    let items = match &param.value.kind {
        Kind::Array(items) => items.as_slice(),
        _ => std::slice::from_ref(&param.value),
    };
    let mut clause = None;
    for item in items {
        if !matches!(item.kind, Kind::Object(_)) {
            return Err(IndexError::parsing(
                format!("[boosting] query does not support [{}]", param.name),
                item.pos,
            ));
        }
        clause = Some(query::parse(item)?);
    }
    Ok(clause)
}

/// `query` on a shard.
///
/// # Errors
///
/// Those of its queries.
pub fn compile(ctx: &Context<'_>, query: &Boosting) -> Result<Compiled, IndexError> {
    Ok(Box::new(Demoted {
        positive: compile::compile(&query.positive, ctx)?,
        negative: compile::compile(&query.negative, &ctx.unscored())?,
        negative_boost: query.negative_boost,
        boost: query.boost,
    }))
}

struct Demoted {
    positive: Compiled,
    negative: Compiled,
    negative_boost: f32,
    boost: f32,
}

impl Clone for Demoted {
    fn clone(&self) -> Self {
        Self {
            positive: self.positive.box_clone(),
            negative: self.negative.box_clone(),
            ..*self
        }
    }
}

impl std::fmt::Debug for Demoted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Demoted")
            .field("positive", &self.positive)
            .field("negative", &self.negative)
            .field("negative_boost", &self.negative_boost)
            .finish_non_exhaustive()
    }
}

impl TantivyQuery for Demoted {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let positive = self.positive.weight(scoring)?;
        if !scoring.is_scoring_enabled() {
            return Ok(positive);
        }
        Ok(Box::new(DemotedWeight {
            positive,
            negative: self.negative.weight(scoring)?,
            negative_boost: self.negative_boost,
            boost: self.boost,
        }))
    }
}

struct DemotedWeight {
    positive: Box<dyn Weight>,
    negative: Box<dyn Weight>,
    negative_boost: f32,
    boost: f32,
}

impl DemotedWeight {
    fn segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Lowered> {
        Ok(Lowered {
            positive: self.positive.scorer(reader, 1.0)?,
            negative: self.negative.scorer(reader, 1.0)?,
            negative_boost: self.negative_boost,
            boost: boost * self.boost,
        })
    }
}

/// The matches of `positive` in a segment. Only a document that somebody asks the score of gets one, as in Lucene.
struct Lowered {
    positive: Box<dyn Scorer>,
    negative: Box<dyn Scorer>,
    negative_boost: Score,
    boost: Score,
}

impl DocSet for Lowered {
    fn advance(&mut self) -> DocId {
        self.positive.advance()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        align(self.positive.as_mut(), target)
    }

    fn doc(&self) -> DocId {
        self.positive.doc()
    }

    fn size_hint(&self) -> u32 {
        self.positive.size_hint()
    }
}

impl Scorer for Lowered {
    /// As Lucene's `FunctionScoreQuery`: the positive query's own score, then the factors in `f64`.
    fn score(&mut self) -> Score {
        let doc = self.positive.doc();
        let is_lowered = is_at(self.negative.as_mut(), doc);
        let by = is_lowered.then_some(self.negative_boost);
        lowered(self.positive.score(), by, self.boost)
    }
}

/// `score`, multiplied with what lowers it and with `boost`.
pub fn lowered(score: Score, by: Option<Score>, boost: Score) -> Score {
    let by = by.map_or(1.0, f64::from);
    f32_of(f64::from(score) * by * f64::from(boost))
}

impl Weight for DemotedWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.segment(reader, boost)?))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let positive = self.positive.explain(reader, doc)?;
        let mut scorer = self.segment(reader, 1.0)?;
        scorer.seek(doc);
        let mut product = Explanation::new("product of:", scorer.score());
        product.add_detail(positive);
        if self.negative.scorer(reader, 1.0)?.seek(doc) == doc {
            product.add_const("Matched boosting query", self.negative_boost);
        }
        Ok(product)
    }
}
