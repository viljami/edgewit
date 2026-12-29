//! `gauss`, `exp` and `linear`: a score that falls with the distance of a number, a date or a place from an origin.

use serde_json::Value;
use tantivy::{DocId, query::Explanation};

use super::{
    leaf::{Numbers, Values, numeric},
    parse::double,
};
use crate::{
    aggs::{render::java_double, zone::Zone},
    date_math,
    error::{ErrorKind, IndexError},
    fields,
    geo::{self, Point},
    json_tree::{Kind, Node},
    mapping::FieldType,
    moment::Unit,
    search::{
        bm25::f32_of,
        column::Columns,
        compile::{Context, text},
        uncreated,
    },
    units::time_value,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Gauss,
    Exp,
    Linear,
}

/// Which of a document's distances counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Min,
    Max,
    Avg,
    Sum,
    Median,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decay {
    shape: Shape,
    pub field: String,
    /// `origin`, `scale`, `offset` and `decay`, whose meaning the field decides.
    params: Vec<(String, Value)>,
    mode: Mode,
}

/// Parses `{"price": {"origin": 10, "scale": 5}, "multi_value_mode": "avg"}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` without a field, `illegal_argument_exception` for an unknown mode.
pub fn parse(shape: Shape, body: &Node) -> Result<Decay, IndexError> {
    let malformed = |pos| IndexError::parsing("malformed score function score parameters.", pos);
    let (mut field, mut mode) = (None, Mode::Min);
    for param in body.fields().unwrap_or_default() {
        match (param.name.as_str(), &param.value.kind) {
            ("multi_value_mode", _) => mode = Mode::parse(&text(&param.value.to_value()))?,
            ("_name", _) => {}
            (name, Kind::Object(params)) => field = Some((name.to_owned(), params)),
            _ => return Err(malformed(param.value.pos)),
        }
    }
    let (field, params) = field.ok_or_else(|| malformed(body.end))?;
    let params = params.iter();
    Ok(Decay {
        shape,
        field,
        params: params
            .map(|param| (param.name.clone(), param.value.to_value()))
            .collect(),
        mode,
    })
}

impl Shape {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "gauss" => Self::Gauss,
            "exp" => Self::Exp,
            "linear" => Self::Linear,
            _ => return None,
        })
    }

    /// The constant that makes the score `decay` at the distance `scale`.
    fn constant(self, scale: f64, decay: f64) -> f64 {
        match self {
            Self::Gauss => 0.5 * scale.powi(2) / decay.ln(),
            Self::Exp => decay.ln() / scale,
            Self::Linear => scale / (1.0 - decay),
        }
    }

    fn score(self, distance: f64, constant: f64) -> f64 {
        match self {
            Self::Gauss => (0.5 * distance.powi(2) / constant).exp(),
            Self::Exp => (constant * distance).exp(),
            Self::Linear => ((constant - distance) / constant).max(0.0),
        }
    }

    /// The score as a formula of `distance`.
    fn shown(self, distance: &str, constant: f64, name: &str) -> String {
        match self {
            Self::Gauss => format!(
                "exp(-0.5*pow({distance},2.0)/{}{name})",
                java_double(-constant)
            ),
            Self::Exp => format!("exp(- {distance} * {}{name})", java_double(-constant)),
            Self::Linear => {
                let constant = java_double(constant);
                format!("max(0.0, (({constant} - {distance})/{constant}{name})")
            }
        }
    }
}

impl Mode {
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for an unknown name.
    pub fn parse(name: &str) -> Result<Self, IndexError> {
        Ok(match name.to_lowercase().as_str() {
            "min" => Self::Min,
            "max" => Self::Max,
            "avg" => Self::Avg,
            "sum" => Self::Sum,
            "median" => Self::Median,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "Illegal sort mode: {name}"
                )));
            }
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Min => "MIN",
            Self::Max => "MAX",
            Self::Avg => "AVG",
            Self::Sum => "SUM",
            Self::Median => "MEDIAN",
        }
    }

    /// One of `distances`; 0 without any, so that a document without the field scores highest.
    #[must_use]
    pub fn select(self, mut distances: Vec<f64>) -> f64 {
        distances.sort_by(f64::total_cmp);
        let (Some(least), Some(most)) = (distances.first(), distances.last()) else {
            return 0.0;
        };
        let (count, sum) = distances.iter().fold((0.0, 0.0), |(count, sum), distance| {
            (count + 1.0, sum + distance)
        });
        match self {
            Self::Min => *least,
            Self::Max => *most,
            Self::Sum => sum,
            Self::Avg => sum / count,
            Self::Median => {
                let middle = distances.len() / 2;
                if distances.len() % 2 == 1 {
                    distances[middle]
                } else {
                    f64::midpoint(distances[middle - 1], distances[middle])
                }
            }
        }
    }
}

/// A decay function on a shard.
#[derive(Debug, Clone)]
pub struct OnShard {
    shape: Shape,
    field: String,
    /// Where its values are.
    column: String,
    /// What the field counts, when it is a date.
    dates: Option<Unit>,
    mode: Mode,
    origin: Origin,
    offset: f64,
    constant: f64,
}

#[derive(Debug, Clone, Copy)]
enum Origin {
    Number(f64),
    Place(Point),
}

/// The values of a decay function's field in a segment.
pub enum OnSegment {
    Numbers(Numbers),
    Places(Columns),
}

/// The parameters as texts or numbers, before the field says what they are.
#[derive(Default)]
struct Params<'a> {
    origin: Option<&'a Value>,
    scale: Option<&'a Value>,
    offset: Option<&'a Value>,
}

impl Decay {
    /// The function on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parsing_exception` for a field that is not mapped or has no distances, `parse_exception` for an
    /// unknown or a missing parameter, and `query_shard_exception` for one that is out of range.
    pub fn on(&self, ctx: &Context<'_>) -> Result<OnShard, IndexError> {
        let field = &self.field;
        let refused = |why: String| IndexError::of(ErrorKind::ParsingException, why);
        let kind = fields::lookup(ctx.mappings, field)
            .ok_or_else(|| refused(format!("unknown field [{field}]")))?;
        let (params, decay) = self.params()?;
        let (origin, scale, offset) = match kind {
            FieldType::Date(_) | FieldType::DateNanos(_) => since(ctx, kind, &params)?,
            FieldType::GeoPoint => from_place(&params, field)?,
            FieldType::Long
            | FieldType::Integer
            | FieldType::Short
            | FieldType::Byte
            | FieldType::UnsignedLong
            | FieldType::Double
            | FieldType::Float
            | FieldType::HalfFloat
            | FieldType::ScaledFloat(_) => {
                let (Some(origin), Some(scale)) = (params.origin, params.scale) else {
                    return Err(IndexError::parse(
                        "both [scale] and [origin] must be set for numeric fields.",
                    ));
                };
                let number = |value| double(value).map_err(|error| uncreated::by(ctx, error));
                let offset = params.offset.map(number).transpose()?;
                (
                    Origin::Number(number(origin)?),
                    number(scale)?,
                    offset.unwrap_or(0.0),
                )
            }
            _ => {
                return Err(refused(format!(
                    "field [{field}] is of type [{}], but only numeric types are supported.",
                    kind.name()
                )));
            }
        };
        if !matches!(kind, FieldType::GeoPoint) {
            numeric(ctx, field)?;
        }
        let checked = |holds: bool, why: &str| {
            if holds {
                Ok(())
            } else {
                Err(failed(ctx, &format!("function_score : {why}")))
            }
        };
        checked(scale > 0.0, "scale must be > 0.0.")?;
        checked(
            decay > 0.0 && decay < 1.0,
            "decay must be in the range [0..1].",
        )?;
        checked(offset >= 0.0, "offset must be > 0.0")?;
        Ok(OnShard {
            shape: self.shape,
            field: field.clone(),
            column: ctx.column(field).to_owned(),
            dates: Unit::of(kind),
            mode: self.mode,
            origin,
            offset,
            constant: self.shape.constant(scale, decay),
        })
    }

    fn params(&self) -> Result<(Params<'_>, f64), IndexError> {
        let (mut params, mut decay) = (Params::default(), 0.5);
        for (name, value) in &self.params {
            match name.as_str() {
                "origin" => params.origin = Some(value),
                "scale" => params.scale = Some(value),
                "offset" => params.offset = Some(value),
                "decay" => decay = double(value)?,
                _ => {
                    return Err(IndexError::parse(format!(
                        "parameter [{name}] not supported!"
                    )));
                }
            }
        }
        Ok((params, decay))
    }
}

/// The refusal of a query that cannot be built on the shard.
fn failed(ctx: &Context<'_>, why: &str) -> IndexError {
    uncreated::refused(ctx, why)
}

/// The origin, scale and offset of a date field, in milliseconds.
fn since(
    ctx: &Context<'_>,
    field: &FieldType,
    params: &Params<'_>,
) -> Result<(Origin, f64, f64), IndexError> {
    let origin = if let Some(origin) = params.origin {
        let format = fields::date_format(field);
        date_math::resolve(&text(origin), format, ctx.now, false, &Zone::UTC)
            .map_err(|error| uncreated::by(ctx, error))?
    } else {
        date_math::reads_now();
        ctx.now
    };
    let millis = |name: &str, value: &Value| {
        let name = format!("DecayFunctionParser.{name}");
        match time_value(&name, &text(value)) {
            Ok(span) => Ok(span.map_or(-1.0, |span| span.as_secs_f64() * 1000.0)),
            Err(error) => Err(uncreated::by(ctx, error)),
        }
    };
    let scale = params
        .scale
        .ok_or_else(|| IndexError::parse("[scale] must be set for date fields."))?;
    let offset = params.offset.map(|offset| millis("offset", offset));
    let origin = f64_of(origin);
    Ok((
        Origin::Number(origin),
        millis("scale", scale)?,
        offset.transpose()?.unwrap_or(0.0),
    ))
}

fn f64_of(n: i64) -> f64 {
    crate::search::column::Num::Int(n).as_f64()
}

/// The origin, scale and offset of a `geo_point` field, in metres.
fn from_place(params: &Params<'_>, field: &str) -> Result<(Origin, f64, f64), IndexError> {
    let scale = params
        .scale
        .ok_or_else(|| IndexError::parse("[origin] and [scale] must be set for geo fields."))?;
    let origin = match params.origin {
        Some(origin) => geo::parse(origin, field).map_err(|refusal| {
            let (geo::Refusal::Malformed(why) | geo::Refusal::OutOfRange(why)) = refusal;
            IndexError::parse(why)
        })?,
        None => Point { lat: 0.0, lon: 0.0 },
    };
    let metres = |value: &Value| {
        let text = text(value);
        geo::distance::metres(&text)
    };
    let offset = params.offset.map(metres).transpose()?;
    Ok((Origin::Place(origin), metres(scale)?, offset.unwrap_or(0.0)))
}

impl OnShard {
    pub fn open(&self, values: &Values<'_>) -> tantivy::Result<Option<OnSegment>> {
        Ok(match self.origin {
            Origin::Number(_) => {
                Numbers::open(values, &self.column, self.dates)?.map(OnSegment::Numbers)
            }
            Origin::Place(_) => values.open(&self.column)?.map(OnSegment::Places),
        })
    }

    /// How far the values of `doc` are past the offset.
    fn distances(&self, segment: &OnSegment, doc: DocId) -> Vec<f64> {
        let past = |distance: f64| (distance - self.offset).max(0.0);
        match (segment, self.origin) {
            (OnSegment::Numbers(numbers), Origin::Number(origin)) => {
                let numbers = numbers.of(doc).into_iter();
                numbers.map(|value| past((value - origin).abs())).collect()
            }
            (OnSegment::Places(columns), Origin::Place(origin)) => points(columns, doc)
                .map(|point| past(origin.distance(&point)))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// [`Self::distances`] as formulas.
    fn formulas(&self, segment: &OnSegment, doc: DocId) -> Vec<String> {
        let offset = java_double(self.offset);
        match (segment, self.origin) {
            (OnSegment::Numbers(numbers), Origin::Number(origin)) => {
                let numbers = numbers.of(doc).into_iter();
                let formula = |value| {
                    format!(
                        "Math.max(Math.abs({}(=doc value) - {}(=origin))) - {offset}(=offset), 0)",
                        java_double(value),
                        java_double(origin)
                    )
                };
                numbers.map(formula).collect()
            }
            (OnSegment::Places(columns), Origin::Place(origin)) => {
                let formula = |point: Point| {
                    format!(
                        "Math.max(arcDistance({}(=doc value),{}(=origin)) - {offset}(=offset), 0)",
                        place(&point),
                        place(&origin)
                    )
                };
                points(columns, doc).map(formula).collect()
            }
            _ => Vec::new(),
        }
    }

    /// What the function gives `doc`.
    pub fn score(&self, segment: &OnSegment, doc: DocId) -> f64 {
        let distance = self.mode.select(self.distances(segment, doc));
        self.shape.score(distance, self.constant)
    }

    /// The function as `_explain` shows it.
    pub fn explain(&self, segment: &OnSegment, doc: DocId, name: &str) -> Explanation {
        let shown = self.formulas(segment, doc);
        let shown = if shown.is_empty() {
            "0.0".to_owned()
        } else {
            shown.join(", ")
        };
        let of = match self.origin {
            Origin::Number(_) => "",
            Origin::Place(_) => " of: ",
        };
        let score = f32_of(self.score(segment, doc));
        let distance = format!("{}{of}[{shown}]", self.mode.name());
        let mut function =
            Explanation::new_with_string(format!("Function for field {}:", self.field), score);
        function.add_detail(Explanation::new_with_string(
            self.shape.shown(&distance, self.constant, name),
            score,
        ));
        function
    }
}

/// The places of `doc`, as OpenSearch reads them.
fn points(columns: &Columns, doc: DocId) -> impl Iterator<Item = Point> {
    let texts = columns.texts(doc).into_iter();
    texts.filter_map(|text| Some(Point::from_indexed(&text)?.stored()))
}

/// A point as OpenSearch's `GeoPoint.toString` writes it.
fn place(point: &Point) -> String {
    format!("{}, {}", java_double(point.lat), java_double(point.lon))
}
