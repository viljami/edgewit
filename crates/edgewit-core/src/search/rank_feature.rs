//! `rank_feature` (ADR 0233): the documents with a number in a `rank_feature` field, or under a name of a `rank_features`
//! field, scored by it.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/rank-feature/>

use num_traits::AsPrimitive;
use tantivy::{
    DocId, DocSet, Score, SegmentReader,
    columnar::Column,
    query::{EmptyQuery, EmptyScorer, EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    column::{Columns, Test, scan},
    compile::{Compiled, Context},
    describe::{boosted, java_float},
    uncreated,
};
use crate::{
    error::IndexError,
    features,
    fields::{self, mapped_name},
    mapping::{FieldType, Mappings},
    store::FIELDS,
};

mod parse;

pub use parse::parse;

/// A parsed `rank_feature` query.
#[derive(Debug, Clone, PartialEq)]
pub struct RankFeature {
    /// The field, with the name of the number behind a dot in a `rank_features` field.
    pub field: String,
    pub function: Function,
    pub boost: f32,
}

/// How a number S becomes a score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Function {
    /// `ln(scaling_factor + S)`.
    Log {
        scaling_factor: f32,
    },
    /// `S / (S + pivot)`; without a pivot, that is about the mean of the shard's numbers.
    Saturation {
        pivot: Option<f32>,
    },
    /// `S^exponent / (S^exponent + pivot^exponent)`.
    Sigmoid {
        pivot: f32,
        exponent: f32,
    },
    Linear,
}

/// The number that a query scores by.
#[derive(Debug, Clone)]
struct Feature {
    /// Its path in the index.
    path: String,
    /// Whether it has a name in a `rank_features` field.
    is_named: bool,
    is_inverse: bool,
}

impl Feature {
    /// The number at `path`, and `None` when no document can have it.
    ///
    /// # Errors
    ///
    /// The type of a field that has no such numbers.
    fn at(mappings: &Mappings, path: &str) -> Result<Option<Self>, &'static str> {
        match fields::lookup(mappings, path) {
            Some(FieldType::RankFeature) => {
                let path = mappings.target(path).into_owned();
                return Ok(Some(Self {
                    is_inverse: mappings.is_inverse(&path),
                    path,
                    is_named: false,
                }));
            }
            Some(FieldType::Object(_)) | None => {}
            Some(other) => return Err(mapped_name(mappings, path, other)),
        }
        Ok(path.rsplit_once('.').and_then(|(within, name)| {
            let is_some = matches!(
                fields::lookup(mappings, within),
                Some(FieldType::RankFeatures)
            );
            is_some.then(|| Self {
                path: features::path(&mappings.target(within), name),
                is_named: true,
                is_inverse: false,
            })
        }))
    }

    /// The field that Lucene has it in, and what it is called there.
    fn names(&self) -> (&str, &str) {
        let named = self.path.rsplit_once('.').filter(|_| self.is_named);
        named.unwrap_or(("_feature", &self.path))
    }
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field of another type, and for a function that is not defined on every number.
pub fn compile(ctx: &Context<'_>, query: &RankFeature) -> Result<Compiled, IndexError> {
    let failed = |why: String| uncreated::refused(ctx, why);
    let feature = Feature::at(ctx.mappings, &query.field).map_err(|kind| {
        failed(format!(
            "[rank_feature] query only works on [rank_feature] fields and features of [rank_features] fields, not \
             [{kind}]"
        ))
    })?;
    let Some(feature) = feature else {
        return Ok(Box::new(EmptyQuery));
    };
    query.function.check(feature.is_inverse).map_err(failed)?;
    Ok(Box::new(FeatureQuery {
        feature,
        function: query.function,
        boost: query.boost,
    }))
}

/// `query` as Lucene shows it, without its boost.
#[must_use]
pub fn describe(mappings: &Mappings, query: &RankFeature) -> String {
    let Ok(Some(feature)) = Feature::at(mappings, &query.field) else {
        return "MatchNoDocsQuery(\"\")".to_owned();
    };
    let (field, name) = feature.names();
    let function = query.function.name();
    let shown = format!("FeatureQuery(field={field}, feature={name}, function={function})");
    boosted(shown, query.boost)
}

impl RankFeature {
    /// The term that stands for its number, as Lucene shows it.
    #[must_use]
    pub fn term(&self, mappings: &Mappings) -> String {
        let Ok(Some(feature)) = Feature::at(mappings, &self.field) else {
            return "MatchNoDocsQuery(\"\")".to_owned();
        };
        let (field, name) = feature.names();
        format!("{field}:{name}")
    }

    /// Whether a score depends on the other numbers of the shard.
    #[must_use]
    pub fn has_mean(&self) -> bool {
        self.function == Function::Saturation { pivot: None }
    }
}

impl Function {
    /// Why it cannot score every number, of which less is better when `is_inverse`.
    fn check(self, is_inverse: bool) -> Result<(), String> {
        let above_0 = |name: &str, value: f32| {
            if value > 0.0 && value.is_finite() {
                Ok(())
            } else {
                Err(format!("{name} must be > 0, got: {}", java_float(value)))
            }
        };
        match self {
            Self::Log { .. } if is_inverse => Err(
                "Cannot use the [log] function with a field that has a negative score impact as it would trigger \
                 negative scores"
                    .to_owned(),
            ),
            Self::Log { scaling_factor: a } if a < 1.0 || !a.is_finite() => Err(format!(
                "scalingFactor must be >= 1, got: {}",
                java_float(a)
            )),
            Self::Saturation { pivot: Some(pivot) } => above_0("pivot", pivot),
            Self::Sigmoid { pivot, exponent } => {
                above_0("pivot", pivot)?;
                above_0("exp", exponent)
            }
            Self::Log { .. } | Self::Saturation { pivot: None } | Self::Linear => Ok(()),
        }
    }

    /// As Lucene shows it.
    fn name(self) -> String {
        match self {
            Self::Log { scaling_factor } => {
                format!("LogFunction(scalingFactor={})", java_float(scaling_factor))
            }
            Self::Saturation { pivot } => {
                let pivot = pivot.map_or_else(|| "null".to_owned(), java_float);
                format!("SaturationFunction(pivot={pivot})")
            }
            Self::Sigmoid { pivot, exponent } => format!(
                "SigmoidFunction(pivot={}, a={})",
                java_float(pivot),
                java_float(exponent)
            ),
            Self::Linear => "LinearFunction".to_owned(),
        }
    }

    /// The score of `number`, `weight` times what the function makes of it, rounded as Lucene does.
    fn score(self, number: f32, weight: f32) -> f32 {
        match self {
            Self::Log { scaling_factor } => {
                (f64::from(weight) * f64::from(scaling_factor + number).ln()).as_()
            }
            Self::Saturation { pivot } => {
                let pivot = pivot.unwrap_or(1.0);
                weight * (1.0 - pivot / (number + pivot))
            }
            Self::Sigmoid { pivot, exponent } => {
                let power = |base: f32| f64::from(base).powf(f64::from(exponent));
                let pivot = power(pivot);
                (f64::from(weight) * (1.0 - pivot / (power(number) + pivot))).as_()
            }
            Self::Linear => weight * number,
        }
    }

    /// What `_explain` says of the score of `number`.
    fn explain(self, feature: &Feature, number: f32, weight: f32) -> Explanation {
        let (name, formula) = match self {
            Self::Log { .. } => ("Log", "w * log(a + S)"),
            Self::Saturation { .. } => ("Saturation", "w * S / (S + k)"),
            Self::Sigmoid { .. } => ("Sigmoid", "w * S^a / (S^a + k^a)"),
            Self::Linear => ("Linear", "w * S"),
        };
        let (field, of) = feature.names();
        let mut out = Explanation::new_with_string(
            format!(
                "{name} function on the {field} field for the {of} feature, computed as {formula} from:"
            ),
            self.score(number, weight),
        );
        out.add_const("w, weight of this function", weight);
        let middle = "k, pivot feature value that would give a score contribution equal to w/2";
        match self {
            Self::Log { scaling_factor } => out.add_const("a, scaling factor", scaling_factor),
            Self::Saturation { pivot } => out.add_const(middle, pivot.unwrap_or(1.0)),
            Self::Sigmoid { pivot, exponent } => {
                out.add_const(middle, pivot);
                let grows = "a, exponent, higher values make the function grow slower before k and faster after k";
                out.add_const(grows, exponent);
            }
            Self::Linear => {}
        }
        out.add_const("S, feature value", number);
        out
    }
}

/// The numbers at `path`, as [`features::kept`] keeps them.
#[derive(Debug, Clone)]
struct FeatureQuery {
    feature: Feature,
    function: Function,
    boost: f32,
}

impl Query for FeatureQuery {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let mut query = self.clone();
        if let (Function::Saturation { pivot: None }, Some(searcher)) =
            (self.function, scoring.searcher())
        {
            let pivot = Some(mean(searcher.segment_readers(), &self.feature.path)?);
            query.function = Function::Saturation { pivot };
        }
        Ok(Box::new(query))
    }
}

/// The mean of the numbers at `path`, as their first 17 bits are counted: at most 3 % off, as in Lucene.
fn mean(segments: &[SegmentReader], path: &str) -> tantivy::Result<f32> {
    let (mut sum, mut count) = (0_i64, 0_i64);
    for reader in segments {
        let columns = Columns::open_in(reader, FIELDS, path)?;
        let Some(column) = columns.only_i64() else {
            continue;
        };
        for number in column.values.iter() {
            sum += number;
            count += 1;
        }
    }
    Ok(match count {
        0 => 1.0,
        // Lucene cuts the mean to a whole number too.
        _ => features::number(sum / count),
    })
}

impl FeatureQuery {
    fn column(&self, reader: &SegmentReader) -> tantivy::Result<Option<(Columns, Column<i64>)>> {
        let columns = Columns::open_in(reader, FIELDS, &self.feature.path)?;
        let column = columns.only_i64().cloned();
        Ok(column.map(|column| (columns, column)))
    }
}

impl Weight for FeatureQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let Some((columns, numbers)) = self.column(reader)? else {
            return Ok(Box::new(EmptyScorer));
        };
        Ok(Box::new(FeatureScorer {
            docs: scan(columns, Test::Exists, reader.max_doc(), 1.0),
            numbers,
            function: self.function,
            weight: self.boost * boost,
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let column = self.column(reader)?;
        let kept = column.and_then(|(_, numbers)| numbers.first(doc));
        let Some(kept) = kept else {
            let why = format!("Document #({doc}) has no number at {}", self.feature.path);
            return Err(tantivy::TantivyError::InvalidArgument(why));
        };
        let number = features::number(kept);
        Ok(self.function.explain(&self.feature, number, self.boost))
    }
}

struct FeatureScorer {
    docs: Box<dyn Scorer>,
    numbers: Column<i64>,
    function: Function,
    weight: f32,
}

impl DocSet for FeatureScorer {
    fn advance(&mut self) -> DocId {
        self.docs.advance()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        self.docs.seek(target)
    }

    fn doc(&self) -> DocId {
        self.docs.doc()
    }

    fn size_hint(&self) -> u32 {
        self.docs.size_hint()
    }
}

impl Scorer for FeatureScorer {
    fn score(&mut self) -> Score {
        let kept = self.numbers.first(self.docs.doc()).unwrap_or_default();
        self.function.score(features::number(kept), self.weight)
    }
}

#[cfg(test)]
mod tests;
