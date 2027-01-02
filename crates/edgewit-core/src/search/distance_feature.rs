//! `distance_feature` (ADR 0251): the documents with a date or a place, scored by how near it is to an origin.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/distance-feature/>

use num_traits::AsPrimitive;
use serde_json::Value;
use tantivy::{
    DocId, DocSet, Score, SegmentReader,
    query::{EmptyQuery, EnableScoring, Explanation, Query, Scorer, Weight},
};

use super::{
    column::{Columns, Num, Test, scan},
    compile::{self, Compiled, Context},
    describe::boosted,
    uncreated,
};
use crate::{
    aggs::{render::java_double, zone::Zone},
    error::{ErrorKind, IndexError},
    fields::{self, mapped_name},
    geo::{self, Point, Refusal},
    mapping::{FieldType, Mappings},
    moment::Unit,
    similarity::whole,
    store::FIELDS,
    units::time_value,
};

mod parse;

pub use parse::parse;

/// A parsed `distance_feature` query.
#[derive(Debug, Clone, PartialEq)]
pub struct DistanceFeature {
    pub field: String,
    pub origin: Origin,
    /// How far from the origin the score is half of `boost`.
    pub pivot: String,
    pub boost: f32,
}

/// Where the best score is; what it means depends on the field.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    Text(String),
    Number(i64),
    Place(Point),
}

impl Origin {
    /// As a date field reads it.
    fn date(&self) -> Value {
        match self {
            Self::Text(text) => text.as_str().into(),
            Self::Number(number) => (*number).into(),
            Self::Place(place) => {
                format!("{}, {}", java_double(place.lat), java_double(place.lon)).into()
            }
        }
    }
}

/// What a query measures on a shard: the distance from the origin, and the one that halves the score.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Measure {
    /// In the unit in which the field keeps its dates.
    Dates { origin: i64, pivot: i64 },
    /// In metres.
    Places { origin: Point, pivot: f64 },
}

/// The value of a document that is the nearest to the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Near {
    distance: f64,
    at: At,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    Date(i64),
    Place(Point),
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field of another type and for a pivot that is no distance above 0, its
/// `parse_exception` for an origin that is no date or place, and its `illegal_state_exception` for a field without
/// `doc_values`.
pub fn compile(ctx: &Context<'_>, query: &DistanceFeature) -> Result<Compiled, IndexError> {
    let measured =
        measured(ctx.mappings, ctx.now, query).map_err(|error| uncreated::by(ctx, error))?;
    let Some((path, measure)) = measured else {
        return Ok(Box::new(EmptyQuery));
    };
    if !ctx.mappings.has_doc_values(&path) {
        let why = format!(
            "unexpected docvalues type NONE for field '{path}' (expected one of [SORTED_NUMERIC, NUMERIC]). Re-index \
             with correct docvalues type."
        );
        return Err(IndexError::of(ErrorKind::IllegalStateException, why));
    }
    if matches!(measure, Measure::Dates { .. }) && !ctx.mappings.is_indexed(&path) {
        return Ok(Box::new(EmptyQuery));
    }
    Ok(Box::new(NearQuery {
        path,
        measure,
        boost: query.boost,
    }))
}

/// `query` as Lucene shows it.
#[must_use]
pub fn describe(mappings: &Mappings, query: &DistanceFeature) -> String {
    let now = super::now();
    let Ok(Some((_, measure))) = measured(mappings, now, query) else {
        let why = "Can't run [distance_feature] query on unmapped fields!";
        return format!("MatchNoDocsQuery(\"{why}\")");
    };
    boosted(measure.shown(), query.boost)
}

/// The path of the field and what is measured in it; `None` without the field.
fn measured(
    mappings: &Mappings,
    now: i64,
    query: &DistanceFeature,
) -> Result<Option<(String, Measure)>, IndexError> {
    let failed = |why: &str| IndexError::illegal_argument(why);
    let field = match fields::lookup(mappings, &query.field) {
        None | Some(FieldType::Object(_)) => return Ok(None),
        Some(field) => field,
    };
    let measure = match (Unit::of(field), field) {
        (Some(unit), _) => {
            let format = fields::date_format(field);
            let rounding = (true, &Zone::UTC);
            let origin = compile::dated(now, field, format, &query.origin.date(), rounding)?;
            let pivot = time(&query.pivot, unit)?;
            if pivot <= 0 {
                return Err(failed(&format!("pivotDistance must be > 0, got {pivot}")));
            }
            Measure::Dates { origin, pivot }
        }
        (None, FieldType::GeoPoint) => {
            let origin = match &query.origin {
                Origin::Place(place) => *place,
                Origin::Text(text) => geo::parse_any(&text.as_str().into()).map_err(|refused| {
                    let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refused;
                    IndexError::parse(why)
                })?,
                Origin::Number(_) => {
                    return Err(failed(
                        "Illegal type [class java.lang.Long] for [origin]! Must be of type [geo_point] or [string] \
                         for geo_point fields!",
                    ));
                }
            };
            for (name, degrees, most) in [
                ("latitude", origin.lat, 90.0),
                ("longitude", origin.lon, 180.0),
            ] {
                if !(-most..=most).contains(&degrees) {
                    let degrees = java_double(degrees);
                    let why = format!(
                        "invalid {name} {degrees}; must be between -{most:.1} and {most:.1}"
                    );
                    return Err(failed(&why));
                }
            }
            let pivot = geo::distance::metres(&query.pivot)?;
            if pivot.is_nan() || pivot <= 0.0 {
                let pivot = java_double(pivot);
                return Err(failed(&format!("pivotDistance must be > 0, got {pivot}")));
            }
            Measure::Places { origin, pivot }
        }
        (None, other) => {
            let kind = mapped_name(mappings, &query.field, other);
            return Err(failed(&format!(
                "Illegal data type of [{kind}]![distance_feature] query can only be run on a date, date_nanos or \
                 geo_point field type!"
            )));
        }
    };
    let path = mappings.target(&query.field).into_owned();
    Ok(Some((path, measure)))
}

/// The time `text` in the unit `unit` of a date field. OpenSearch refuses it below -1 as no time, and at -1 as no pivot.
fn time(text: &str, unit: Unit) -> Result<i64, IndexError> {
    let name = "distance_feature.pivot";
    if text.ends_with('M') {
        // A month, and no minute.
        return Err(IndexError::illegal_argument(format!(
            "failed to parse setting [{name}] with value [{text}] as a time value: unit is missing or unrecognized"
        )));
    }
    let (sign, read) = match time_value(name, text)? {
        Some(time) => (1, time),
        // -1 alone counts milliseconds.
        None if text.trim() == "-1" => (-1, std::time::Duration::from_millis(1)),
        None => {
            let time = time_value(name, text.trim().trim_start_matches('-'))?;
            (-1, time.unwrap_or_default())
        }
    };
    let count = match unit {
        // Beyond the 584 years that the time holds.
        Unit::Millis if let Some(days) = days(text) => days.saturating_mul(86_400_000),
        Unit::Millis => read.as_millis(),
        Unit::Nanos => read.as_nanos(),
    };
    Ok(sign * i64::try_from(count).unwrap_or(i64::MAX))
}

/// The days of a `text` like `7d`.
fn days(text: &str) -> Option<u128> {
    let days = text.trim().strip_suffix(['d', 'D'])?;
    days.trim().parse().ok()
}

impl Measure {
    /// As Lucene shows it.
    fn shown(self) -> String {
        match self {
            Self::Dates { origin, pivot } => {
                format!("LongDistanceFeatureQuery(field=,origin={origin},pivotDistance={pivot})")
            }
            Self::Places { origin, pivot } => format!(
                "LatLonPointDistanceFeatureQuery(field=,originLat={},originLon={},pivotDistance={})",
                java_double(origin.lat),
                java_double(origin.lon),
                java_double(pivot)
            ),
        }
    }

    /// The value of `doc` that is the nearest; `None` when it has none.
    fn nearest(self, columns: &Columns, doc: DocId) -> Option<Near> {
        match self {
            Self::Dates { origin, .. } => {
                let near = |value: Num| match value {
                    Num::Int(value) => Some((value.saturating_sub(origin).saturating_abs(), value)),
                    _ => None,
                };
                let near = columns.numbers(doc).filter_map(near).min();
                near.map(|(far, value)| Near {
                    distance: far.as_(),
                    at: At::Date(value),
                })
            }
            Self::Places { origin, .. } => {
                let texts = columns.texts(doc).into_iter();
                let places = texts.filter_map(|text| Some(Point::from_indexed(&text)?.stored()));
                let near = places.map(|place| Near {
                    distance: origin.distance(&place),
                    at: At::Place(place),
                });
                near.min_by(|one, other| one.distance.total_cmp(&other.distance))
            }
        }
    }

    /// The score at `distance`, reckoned as Lucene does.
    fn score(self, distance: f64, weight: f32) -> f32 {
        let pivot = match self {
            Self::Dates { pivot, .. } => pivot.as_(),
            Self::Places { pivot, .. } => pivot,
        };
        (f64::from(weight) * (pivot / (pivot + distance))).as_()
    }

    fn explain(self, Near { distance, at }: Near, weight: f32) -> Explanation {
        let score = self.score(distance, weight);
        let of = match self {
            Self::Dates { .. } => "value - origin",
            Self::Places { .. } => "distance",
        };
        let mut out = Explanation::new_with_string(
            format!(
                "Distance score, computed as weight * pivotDistance / (pivotDistance + abs({of})) from:"
            ),
            score,
        );
        out.add_const("weight", weight);
        match self {
            Self::Dates { origin, pivot } => {
                add_whole(&mut out, "pivotDistance", pivot);
                add_whole(&mut out, "origin", origin);
            }
            Self::Places { origin, pivot } => {
                out.add_const("pivotDistance", pivot.as_());
                out.add_const("originLat", origin.lat.as_());
                out.add_const("originLon", origin.lon.as_());
            }
        }
        match at {
            At::Date(value) => add_whole(&mut out, "current value", value),
            At::Place(place) => {
                out.add_const("current lat", place.lat.as_());
                out.add_const("current lon", place.lon.as_());
                out.add_const("distance", distance.as_());
            }
        }
        out
    }
}

/// The documents with a value at `path`, scored by the nearest.
#[derive(Debug, Clone)]
struct NearQuery {
    path: String,
    measure: Measure,
    boost: f32,
}

impl Query for NearQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl NearQuery {
    fn columns(&self, reader: &SegmentReader) -> tantivy::Result<Columns> {
        Columns::open_in(reader, FIELDS, &self.path)
    }
}

impl Weight for NearQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let docs = scan(self.columns(reader)?, Test::Exists, reader.max_doc(), 1.0);
        Ok(Box::new(NearScorer {
            docs,
            columns: self.columns(reader)?,
            measure: self.measure,
            weight: self.boost * boost,
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let near = self.measure.nearest(&self.columns(reader)?, doc);
        let near = near.ok_or_else(|| {
            let why = format!(
                "Document {doc} doesn't have a value for field {}",
                self.path
            );
            tantivy::TantivyError::InvalidArgument(why)
        })?;
        Ok(self.measure.explain(near, self.boost))
    }
}

struct NearScorer {
    docs: Box<dyn Scorer>,
    columns: Columns,
    measure: Measure,
    weight: f32,
}

impl DocSet for NearScorer {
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

impl Scorer for NearScorer {
    fn score(&mut self) -> Score {
        let near = self.measure.nearest(&self.columns, self.docs.doc());
        near.map_or(0.0, |near| self.measure.score(near.distance, self.weight))
    }
}

/// Adds the number `value` to what `explanation` is computed from, a date before 1970 rounded.
fn add_whole(explanation: &mut Explanation, what: &'static str, value: i64) {
    match u64::try_from(value) {
        Ok(value) => explanation.add_detail(whole(what, value)),
        Err(_) => explanation.add_const(what, value.as_()),
    }
}

#[cfg(test)]
mod tests;
