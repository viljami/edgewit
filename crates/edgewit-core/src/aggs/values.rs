//! The values an aggregation reads from a document's `_fields` columns, typed by the field's mapping, and how they
//! show as text (`key_as_string`, `value_as_string`).

use std::{cmp::Ordering, sync::Arc};

use num_traits::AsPrimitive;

use serde_json::Value;
use tantivy::DocId;

use crate::{
    date_format::{self, Fill},
    date_render,
    error::IndexError,
    fields,
    geo::{
        self, Point, Refusal,
        shape::{Reading, Surface, pieces::Indexable},
    },
    mapping::FieldType,
    search::column::{Columns, Num},
    sketch::Stored,
    unsigned,
};

/// How a field's values read and show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Not mapped (or an object): no values.
    Unmapped,
    Keyword,
    /// Numbers whose keys are their texts ([`super::value_type`]).
    Written,
    /// A `geo_point`: only counted ([`crate::geo`]).
    GeoPoint,
    /// A `geo_shape`: whether there is one.
    Shape,
    /// The sketch of many values, for a `cardinality` ([`crate::sketch`]).
    Sketch,
    /// The same, as its pieces ([`crate::geo::shape::pieces`]).
    Pieces,
    /// Ranges ([`crate::ranges`]): those of a document are one value.
    Range,
    /// An `ip` field: keys are indexed texts that sort as the addresses do, and show as addresses ([`crate::ip`]).
    Ip,
    /// `long`, `integer`, `short` and `byte`.
    Integer,
    /// `unsigned_long`.
    Unsigned,
    Double,
    /// A `float`: values at `f32` precision, widened.
    Float,
    Bool,
    /// A date, shown in its format.
    Date(String),
}

impl Typed {
    /// The type of `field`; a date shows in `format` when the aggregation gives one.
    #[must_use]
    pub fn of(field: Option<&FieldType>, format: Option<&str>) -> Self {
        match field {
            Some(FieldType::Keyword | FieldType::Binary(_)) => Self::Keyword,
            Some(FieldType::Hll(_)) => Self::Sketch,
            Some(FieldType::Ip) => Self::Ip,
            Some(FieldType::GeoPoint) => Self::GeoPoint,
            Some(FieldType::GeoShape(_)) => Self::Shape,
            Some(FieldType::Range(_)) => Self::Range,
            Some(FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte) => {
                Self::Integer
            }
            Some(FieldType::UnsignedLong) => Self::Unsigned,
            Some(FieldType::Double | FieldType::ScaledFloat(_)) => Self::Double,
            Some(FieldType::Float | FieldType::HalfFloat) => Self::Float,
            Some(FieldType::Boolean) => Self::Bool,
            Some(date @ (FieldType::Date(_) | FieldType::DateNanos(_))) => {
                Self::Date(date_format::for_field(format, fields::date_format(date)).into_owned())
            }
            // `plan` refuses text, completion and vector fields before this.
            Some(
                FieldType::Object(_)
                | FieldType::Text(_)
                | FieldType::Completion(_)
                | FieldType::FlatObject
                | FieldType::RankFeature
                | FieldType::RankFeatures
                | FieldType::SparseVector
                | FieldType::Percolator
                | FieldType::XyPoint
                | FieldType::XyShape(_)
                | FieldType::Knn(_)
                | FieldType::Alias(_)
                | FieldType::Multi(_),
            )
            | None => Self::Unmapped,
        }
    }

    /// Replaces `out` with the values of `doc`.
    pub fn values_into(&self, columns: &Columns, doc: DocId, out: &mut Vec<Val>) {
        out.clear();
        match self {
            Self::Unmapped => {}
            // OpenSearch reads keywords and ips from sorted-set doc values: each value of a document once, in
            // byte order.
            Self::Keyword | Self::Ip | Self::Range | Self::Pieces | Self::Sketch => {
                let mut texts = columns.texts(doc);
                texts.sort_unstable();
                texts.dedup();
                out.extend(texts.into_iter().map(|text| Val::Text(text.into())));
            }
            Self::Written => {
                let texts = columns.numbers(doc).map(|number| match number {
                    Num::Int(n) => n.to_string(),
                    Num::Big(n) => n.to_string(),
                    Num::Float(f) => super::render::java_double(f),
                });
                let mut texts: Vec<String> = texts.collect();
                texts.sort_unstable();
                out.extend(texts.into_iter().map(|text| Val::Text(text.into())));
            }
            Self::GeoPoint => {
                let texts = columns.texts(doc);
                let mut points: Vec<Point> = texts
                    .iter()
                    .filter_map(|text| Point::from_indexed(text))
                    .collect();
                points.sort_by(|a, b| a.lat.total_cmp(&b.lat).then(a.lon.total_cmp(&b.lon)));
                out.extend(points.iter().map(|point| Val::Point(point.stored())));
            }
            Self::Bool | Self::Shape => {
                out.extend(columns.bools(doc).map(|b| Val::Int(i64::from(b))));
            }
            Self::Integer | Self::Unsigned | Self::Date(_) => {
                out.extend(columns.numbers(doc).map(|n| match n {
                    Num::Int(n) => Val::Int(n),
                    Num::Big(n) => Val::Big(n),
                    Num::Float(f) => Val::Float(f),
                }));
            }
            Self::Double | Self::Float => {
                out.extend(columns.numbers(doc).map(|n| Val::Float(n.as_f64())));
            }
        }
    }

    /// A `missing` value as this field reads it.
    #[must_use]
    pub fn read(&self, value: &Value) -> Option<Val> {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(_) | Value::Bool(_) => value.to_string(),
            _ => return None,
        };
        match self {
            Self::Shape | Self::Range => None,
            Self::Pieces => shape(value).ok(),
            Self::Sketch => Stored::of_text(&text).map(|_| Val::Text(text.into())),
            Self::Unmapped | Self::Keyword | Self::Written => Some(Val::Text(text.into())),
            Self::GeoPoint => geo::parse(&text.into(), "missing").ok().map(Val::Point),
            Self::Ip => crate::ip::encode(&text).map(|text| Val::Text(text.into())),
            Self::Bool => match text.as_str() {
                "true" => Some(Val::Int(1)),
                "false" => Some(Val::Int(0)),
                _ => None,
            },
            // OpenSearch reads a numeric `missing` as a double: `1e3` is the long 1000, and `1.5` turns the
            // aggregation's values into doubles ([`Typed::widened`]).
            Self::Integer => text.parse().ok().map(Val::Int).or_else(|| {
                java_double(&text).map(|f| match whole(f) {
                    Some(n) => Val::Int(n),
                    None => Val::Float(f),
                })
            }),
            Self::Unsigned => unsigned::read(&text).ok().map(|read| Val::of(read.whole)),
            Self::Double | Self::Float => java_double(&text).map(Val::Float),
            Self::Date(format) => date_format::parse(format, &text, Fill::Start).map(Val::Int),
        }
    }

    /// OpenSearch's shard error for a `missing` value that this field cannot read, as `read` gave `None` for it.
    #[must_use]
    pub fn unreadable(&self, value: &Value) -> Option<IndexError> {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(_) | Value::Bool(_) => value.to_string(),
            _ => return None,
        };
        match self {
            Self::Unmapped | Self::Keyword | Self::Written | Self::Shape | Self::Range => None,
            Self::Pieces => {
                let why =
                    format!("Unable to parse the missing value [{text}] provided in the input.");
                let cause = shape(value).err();
                Some(IndexError::parse(why).with_caused_by(cause?))
            }
            Self::Sketch => Some(IndexError::illegal_argument(format!(
                "the missing value [{text}] is not an HLL++ sketch in Base64"
            ))),
            Self::GeoPoint => match geo::parse(&text.into(), "missing") {
                Err(Refusal::Malformed(why) | Refusal::OutOfRange(why)) => {
                    Some(IndexError::parse(why))
                }
                Ok(_) => None,
            },
            Self::Ip => Some(IndexError::illegal_argument(format!(
                "'{text}' is not an IP string literal."
            ))),
            Self::Bool => Some(IndexError::illegal_argument(format!(
                "Cannot parse boolean [{text}], expected either [true] or [false]"
            ))),
            Self::Integer | Self::Unsigned | Self::Double | Self::Float => {
                Some(crate::java_number::refusal(&text))
            }
            Self::Date(format) => Some(crate::date_math::unparsable(&text, format)),
        }
    }

    /// The type an aggregation reads with `missing`: a long field with a fractional `missing` value reads as doubles,
    /// as in OpenSearch.
    #[must_use]
    pub fn widened(self, missing: Option<&Val>) -> Self {
        match (self, missing) {
            (Self::Integer, Some(Val::Float(_))) => Self::Double,
            (typed, _) => typed,
        }
    }

    /// As [`Typed::text`], a date shown as local time in `zone`, with its offset.
    #[must_use]
    pub fn text_in(&self, value: f64, zone: &super::zone::Zone) -> Option<String> {
        match self {
            Self::Date(format) if *zone != super::zone::Zone::UTC => {
                Some(date_render::render_at(format, to_i64(value), zone))
            }
            _ => self.text(value),
        }
    }

    /// A bucket key as JSON: an address for an `ip` field, else the key itself.
    #[must_use]
    pub fn key_value(&self, key: &Key) -> Option<Value> {
        match (self, key) {
            (Self::Ip, Key::Text(text)) => crate::ip::decode(text).map(Value::String),
            _ => None,
        }
    }

    /// A number as text, as OpenSearch's `DocValueFormat` shows it: a date in its format, a boolean as `true` or
    /// `false`; `None` for plain numbers.
    #[must_use]
    pub fn text(&self, value: f64) -> Option<String> {
        match self {
            Self::Date(format) => Some(date_render::render(format, to_i64(value))),
            Self::Bool => Some((value != 0.0).to_string()),
            Self::Unsigned => Some(super::render::java_double(value)),
            _ => None,
        }
    }
}

/// One value of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i64),
    /// A whole number past the end of an `i64`.
    Big(u64),
    Float(f64),
    Text(Arc<str>),
    /// A `geo_point`.
    Point(Point),
    /// What a document without a value has in a `composite` that asks for those.
    Nothing,
}

impl Val {
    #[must_use]
    pub fn of(number: u64) -> Self {
        i64::try_from(number).map_or(Self::Big(number), Self::Int)
    }

    /// The value as a number; keywords have none.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Int(n) => Some(to_f64(*n)),
            Self::Big(n) => Some(n.as_()),
            Self::Float(f) => Some(*f),
            Self::Text(_) | Self::Point(_) | Self::Nothing => None,
        }
    }

    /// The value as a time in milliseconds.
    #[must_use]
    pub fn millis(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Big(_) => Some(i64::MAX),
            Self::Float(f) => Some(to_i64(*f)),
            Self::Text(_) | Self::Point(_) | Self::Nothing => None,
        }
    }

    /// The value as a bucket key.
    #[must_use]
    pub fn key(&self) -> Key {
        match self {
            Self::Int(n) => Key::Long(*n),
            Self::Big(n) => Key::Big(*n),
            Self::Float(f) => Key::Double(*f),
            Self::Text(text) => Key::Text(Arc::clone(text)),
            Self::Point(point) => Key::Text(point.indexed().into()),
            Self::Nothing => Key::Nothing,
        }
    }
}

/// A bucket key: ordered numerically, keywords by their bytes, no value before all others.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Key {
    Long(i64),
    Double(f64),
    /// Shared by the buckets of one value.
    Text(Arc<str>),
    /// A whole number past the end of an `i64`. Below the others, because nodes send each other keys by their place here.
    Big(u64),
    /// That of the documents without a value, in a `composite` with `missing_bucket`.
    Nothing,
}

impl Key {
    /// The key as a number; a text is none.
    #[must_use]
    pub fn number(&self) -> Option<Num> {
        match self {
            Self::Long(n) => Some(Num::Int(*n)),
            Self::Big(n) => Some(Num::Big(*n)),
            Self::Double(n) => Some(Num::Float(*n)),
            Self::Text(_) | Self::Nothing => None,
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Nothing => 0,
            Self::Long(_) | Self::Big(_) | Self::Double(_) => 1,
            Self::Text(_) => 2,
        }
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Long(a), Self::Long(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => a.as_bytes().cmp(b.as_bytes()),
            (a, b) => match (a.number(), b.number()) {
                (Some(a), Some(b)) => a.compare(b),
                _ => a.rank().cmp(&b.rank()),
            },
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

/// The pieces of the shape `value`.
fn shape(value: &Value) -> Result<Val, IndexError> {
    let how = Reading {
        on: Surface::Globe,
        right: true,
        coerce: false,
        ignore_z: true,
    };
    let shape = geo::shape::read(value, how)?;
    Ok(Val::Text(Indexable::on(&shape, how)?.code.into()))
}

/// An `i64` as the nearest `f64` (ties to even), as Java's `(double)` widening gives it.
#[must_use]
pub fn to_f64(n: i64) -> f64 {
    n.as_()
}

/// How many as a double.
#[must_use]
pub fn count_f64(n: u64) -> f64 {
    to_f64(i64::try_from(n).unwrap_or(i64::MAX))
}

/// An `f64` rounded toward negative infinity, as an `i64` (saturating).
#[must_use]
pub fn to_i64(value: f64) -> i64 {
    value.floor().as_()
}

#[cfg(test)]
mod tests;

/// Java's `Double.parseDouble`: surrounding whitespace and a `d` or `f` suffix allowed, and of the special values only
/// `NaN` and `Infinity` (signed), where Rust also takes `inf` and `nan` in any case.
fn java_double(text: &str) -> Option<f64> {
    let text = text.trim_matches(|c: char| c <= ' ');
    let digits = text.strip_suffix(['d', 'D', 'f', 'F']).unwrap_or(text);
    let unsigned = digits.trim_start_matches(['+', '-']);
    let special = matches!(unsigned, "NaN" | "Infinity");
    let numeral = unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && !unsigned.contains(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E'));
    (special || numeral).then(|| digits.parse().ok()).flatten()
}

/// `f` as a long when it is a whole number a long holds.
fn whole(f: f64) -> Option<i64> {
    let fits = f.fract() == 0.0 && f >= to_f64(i64::MIN) && f < to_f64(i64::MAX);
    fits.then(|| f.as_())
}
