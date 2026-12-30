//! The score that a model gives a document by the scores of its features. Every document has one, whether a feature matches
//! it or not.

use std::{fmt::Write as _, sync::Arc};

use edgewit_ltr::{expression::Expression, ranker::Ranker};
use num_traits::AsPrimitive;
use serde_json::Value as Json;
use tantivy::{
    DocAddress, DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{AllQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::script::{Logged, OnShard, Running, Script};
use crate::{
    error::IndexError,
    search::{
        boolean::lazy::is_at,
        compile::{self, Compiled, Context},
        query::Query,
    },
    stop,
};

/// A model and what it scores.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    pub features: Vec<Feature>,
    pub ranker: Arc<Ranker>,
    pub boost: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// None when it is a query without a name.
    pub name: Option<String>,
    pub of: Of,
}

/// What gives a feature its score.
#[derive(Debug, Clone, PartialEq)]
pub enum Of {
    Query(Box<Query>),
    /// The features before it.
    Derived {
        expression: Arc<Expression>,
        /// What the names in the expression stand for.
        operands: Vec<Operand>,
        text: String,
    },
    Script(Box<Script>),
    /// Nothing: the search leaves it out.
    Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Operand {
    Number(f64),
    /// The score of the feature at this place.
    Feature(usize),
}

impl Ranked {
    /// Whether scripts score some of the features.
    #[must_use]
    pub fn has_scripts(&self) -> bool {
        let mut features = self.features.iter();
        features.any(|feature| matches!(feature.of, Of::Script(_)))
    }

    pub fn queries(&self) -> impl Iterator<Item = &Query> {
        self.features
            .iter()
            .filter_map(|feature| match &feature.of {
                Of::Query(query) => Some(&**query),
                _ => None,
            })
    }

    pub fn queries_mut(&mut self) -> impl Iterator<Item = &mut Query> {
        let features = self.features.iter_mut();
        features.filter_map(|feature| match &mut feature.of {
            Of::Query(query) => Some(&mut **query),
            _ => None,
        })
    }
}

/// `query` on a shard.
pub(super) fn compile(ctx: &Context<'_>, query: &Ranked) -> Result<Compiled, IndexError> {
    Ok(Box::new(on(ctx, query)?))
}

fn on(ctx: &Context<'_>, query: &Ranked) -> Result<RankedQuery, IndexError> {
    let names = query.features.iter().map(|feature| feature.name.as_deref());
    let names = names.map(|name| name.unwrap_or_default().into()).collect();
    let features = query.features.iter().map(|feature| {
        Ok(Part {
            name: feature.name.clone(),
            of: match &feature.of {
                Of::Query(query) => Source::Query(compile::compile(query, ctx)?),
                Of::Derived {
                    expression,
                    operands,
                    text,
                } => Source::Derived(Arc::new(Derived {
                    expression: Arc::clone(expression),
                    operands: operands.clone(),
                    text: text.clone(),
                })),
                Of::Script(script) => Source::Script(Arc::new(OnShard::new(ctx, script, &names)?)),
                Of::Inactive => Source::Inactive,
            },
        })
    });
    Ok(RankedQuery {
        features: features.collect::<Result<_, IndexError>>()?,
        ranker: Arc::clone(&query.ranker),
        boost: query.boost,
    })
}

/// A feature on a shard, whose query is `Q`: compiled, weighed, or at a document.
struct Part<Q> {
    name: Option<String>,
    of: Source<Q>,
}

enum Source<Q> {
    Query(Q),
    Derived(Arc<Derived>),
    Script(Arc<OnShard>),
    Inactive,
}

#[derive(Debug)]
struct Derived {
    expression: Arc<Expression>,
    operands: Vec<Operand>,
    text: String,
}

impl Derived {
    /// The score, when the features have the scores `vector`.
    fn score(&self, vector: &[Score]) -> Score {
        let value = |place: usize| match self.operands[place] {
            Operand::Number(number) => number,
            Operand::Feature(place) => vector[place].into(),
        };
        self.expression.value(value).as_()
    }
}

impl<Q> Part<Q> {
    /// The part with what `make` makes of its query.
    fn try_map<R, E>(&self, make: impl FnOnce(&Q) -> Result<R, E>) -> Result<Part<R>, E> {
        Ok(Part {
            name: self.name.clone(),
            of: match &self.of {
                Source::Query(query) => Source::Query(make(query)?),
                Source::Derived(derived) => Source::Derived(Arc::clone(derived)),
                Source::Script(script) => Source::Script(Arc::clone(script)),
                Source::Inactive => Source::Inactive,
            },
        })
    }
}

/// [`Ranked`] on a shard.
struct RankedQuery {
    features: Vec<Part<Compiled>>,
    ranker: Arc<Ranker>,
    boost: f32,
}

impl Clone for RankedQuery {
    fn clone(&self) -> Self {
        let features = self.features.iter().map(|part| {
            let Ok(part) =
                part.try_map(|query| Ok::<_, std::convert::Infallible>(query.box_clone()));
            part
        });
        Self {
            features: features.collect(),
            ranker: Arc::clone(&self.ranker),
            boost: self.boost,
        }
    }
}

impl std::fmt::Debug for RankedQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RankedQuery")
            .field("features", &self.features.len())
            .field("ranker", &self.ranker.name())
            .finish_non_exhaustive()
    }
}

impl TantivyQuery for RankedQuery {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        if !scoring.is_scoring_enabled() {
            return AllQuery.weight(scoring);
        }
        Ok(Box::new(weighed(self, scoring)?))
    }
}

fn weighed(query: &RankedQuery, scoring: EnableScoring<'_>) -> tantivy::Result<RankedWeight> {
    let features = query.features.iter();
    let features = features.map(|part| part.try_map(|query| query.weight(scoring)));
    Ok(RankedWeight {
        features: features.collect::<tantivy::Result<_>>()?,
        ranker: Arc::clone(&query.ranker),
        boost: query.boost,
    })
}

struct RankedWeight {
    features: Vec<Part<Box<dyn Weight>>>,
    ranker: Arc<Ranker>,
    boost: f32,
}

impl RankedWeight {
    fn vectors(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Vectors> {
        let features = self.features.iter();
        let features = features
            .map(|part| part.try_map(|weight| weight.scorer(reader, boost)))
            .collect::<tantivy::Result<Vec<_>>>()?;
        let scripts = self.features.iter().map(|part| match &part.of {
            Source::Script(script) => script.on_segment(reader).map(Some),
            _ => Ok(None),
        });
        Ok(Vectors {
            scripts: scripts.collect::<tantivy::Result<_>>()?,
            vector: vec![0.0; features.len()],
            features,
            missing: self.ranker.missing(),
        })
    }
}

/// The scores of the features of one document after another.
struct Vectors {
    features: Vec<Part<Box<dyn Scorer>>>,
    /// The scripts among the features, at their places.
    scripts: Vec<Option<Running>>,
    vector: Vec<Score>,
    /// The score of a feature that does not match.
    missing: Score,
}

impl Vectors {
    /// Takes the scores for `doc`, which is not before the last one, and gives `take` those of the features that match,
    /// by their places. The scripts write into `log` if there is one.
    fn at(
        &mut self,
        doc: DocId,
        log: Option<&Logged>,
        mut take: impl FnMut(usize, Score),
    ) -> Result<(), IndexError> {
        self.vector.fill(self.missing);
        for (place, part) in self.features.iter_mut().enumerate() {
            let score = match &mut part.of {
                Source::Inactive => continue,
                Source::Derived(derived) => derived.score(&self.vector),
                Source::Script(_) => match &mut self.scripts[place] {
                    Some(script) => script.score(doc, &self.vector, log)?,
                    None => continue,
                },
                Source::Query(scorer) => {
                    if !is_at(scorer.as_mut(), doc) {
                        continue;
                    }
                    scorer.score()
                }
            };
            self.vector[place] = score;
            take(place, score);
        }
        Ok(())
    }
}

impl Weight for RankedWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let vectors = self.vectors(reader, boost * self.boost)?;
        Ok(Box::new(RankedScorer {
            vectors,
            ranker: Arc::clone(&self.ranker),
            end: reader.max_doc(),
            doc: if reader.max_doc() == 0 { TERMINATED } else { 0 },
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut vectors = self.vectors(reader, self.boost)?;
        let mut met = vec![None; self.features.len()];
        vectors.at(doc, None, |place, score| met[place] = Some(score))?;
        let score = self.ranker.score(&mut vectors.vector);
        let model = format!(" LtrModel: {} using features:", self.ranker.name());
        let mut explained = Explanation::new_with_string(model, score);
        for (place, part) in self.features.iter().enumerate() {
            let name = part.name.as_ref();
            let name = name.map_or_else(String::new, |name| format!("({name})"));
            let mut shown = format!("Feature {place}{name}:");
            let Some(score) = met[place] else {
                let missing = vectors.missing;
                let _ = write!(shown, " [no match, default value of {missing:.2} used]");
                explained.add_detail(Explanation::new_with_string(shown, 0.0));
                continue;
            };
            let mut of_feature = Explanation::new_with_string(shown, score);
            of_feature.add_detail(match &part.of {
                Source::Query(weight) => weight.explain(reader, doc)?,
                Source::Derived(derived) => Explanation::new_with_string(
                    format!("Evaluation of derived expression: {}", derived.text),
                    score,
                ),
                Source::Script(script) => {
                    let mut from = Explanation::new("_score: ", 0.0);
                    from.add_detail(Explanation::new("none", 0.0));
                    let mut of_script = Explanation::new_with_string(script.shown(), score);
                    of_script.add_detail(from);
                    of_script
                }
                Source::Inactive => continue,
            });
            explained.add_detail(of_feature);
        }
        Ok(explained)
    }
}

/// Every document of a segment with its score.
struct RankedScorer {
    vectors: Vectors,
    ranker: Arc<Ranker>,
    /// How many documents there are.
    end: DocId,
    doc: DocId,
}

impl DocSet for RankedScorer {
    fn advance(&mut self) -> DocId {
        if self.doc != TERMINATED {
            self.seek(self.doc + 1);
        }
        self.doc
    }

    fn seek(&mut self, target: DocId) -> DocId {
        self.doc = if target < self.end {
            target
        } else {
            TERMINATED
        };
        self.doc
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn size_hint(&self) -> u32 {
        self.end
    }
}

impl Scorer for RankedScorer {
    fn score(&mut self) -> Score {
        if let Err(error) = self.vectors.at(self.doc, None, |_, _| {}) {
            stop::fail(error);
            return 0.0;
        }
        self.ranker.score(&mut self.vectors.vector)
    }
}

/// What is logged of a document.
#[derive(Debug, Clone, Default)]
pub(super) struct Seen {
    /// What the features score, without the boost; `None` for those that do not match.
    pub scores: Vec<Option<Score>>,
    /// What the scripts log.
    pub more: Option<Json>,
}

/// What is logged of the features of `query` in each of the documents at `addresses`.
pub(super) fn scores(
    ctx: &Context<'_>,
    query: &Ranked,
    addresses: &[DocAddress],
) -> Result<Vec<Seen>, IndexError> {
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let size = query.features.len();
    let query = RankedQuery {
        // A derived feature reads 0 where another does not match, whatever the model has there.
        ranker: Arc::new(Ranker::sum(size)),
        ..on(ctx, query)?
    };
    let scoring = EnableScoring::enabled_from_searcher(ctx.searcher);
    let weight = weighed(&query, scoring).map_err(io)?;
    let mut places: Vec<usize> = (0..addresses.len()).collect();
    places.sort_by_key(|place| addresses[*place]);
    let segment = |place: &usize| addresses[*place].segment_ord;
    let nothing = Seen {
        scores: vec![None; size],
        more: None,
    };
    let mut seen = vec![nothing; addresses.len()];
    for places in places.chunk_by(|a, b| segment(a) == segment(b)) {
        stop::check()?;
        let reader = ctx.searcher.segment_reader(segment(&places[0]));
        let mut vectors = weight.vectors(reader, 1.0).map_err(io)?;
        for place in places {
            let (own, log) = (&mut seen[*place], Logged::new());
            vectors.at(addresses[*place].doc_id, Some(&log), |feature, score| {
                own.scores[feature] = Some(score);
            })?;
            own.more = log.taken()?;
        }
    }
    Ok(seen)
}
