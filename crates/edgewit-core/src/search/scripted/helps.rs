//! What scripts ask of a search: distances, words that the index knows, random numbers, and how a score came about.

use std::io;

use edgewit_painless::{
    classes::Done,
    fault::{Fault, null, thrown},
    value::{Object, Value, items, show},
};
use num_traits::AsPrimitive;

use super::live::Live;
use crate::{
    aggs::zone::Zone,
    date_math,
    error::IndexError,
    fields,
    geo::{self, Point, Refusal, distance::Distance},
    java_hash,
    mapping::{DEFAULT_DATE_FORMAT, FieldType},
    painless::fault_of,
    search::{
        function_score::{mix, share},
        ltr::words::Word,
        slice::murmur3,
        text::stats_of,
    },
    units,
};

impl Live {
    /// What the function `name` of a script gives for `of`.
    ///
    /// # Errors
    ///
    /// What OpenSearch's throws.
    pub(super) fn help(&self, name: &str, of: &[Value]) -> Done {
        match (name, of) {
            ("explain", [text]) => {
                let text = (!text.is_null()).then(|| show(text));
                *self.explained.borrow_mut() = text;
                Ok(Value::Null)
            }
            ("emit", of) => {
                self.emitted.borrow_mut().add(of)?;
                Ok(Value::Null)
            }
            ("arcDistance" | "planeDistance", [from, lat, lon]) => {
                let to = Point {
                    lat: number(lat)?,
                    lon: number(lon)?,
                };
                Ok(apart(point(from)?, to, name == "planeDistance"))
            }
            ("geohashDistance", [from, hash]) => {
                let to = geo::hash::corner(&show(hash)).map_err(unplaced)?;
                Ok(apart(point(from)?, to, false))
            }
            ("pointsApart", [origin, scale, offset, _, from]) => {
                let origin = geo::parse_any(&show(origin).into()).map_err(unplaced)?;
                let metres = |of: &Value| geo::distance::metres(&show(of)).map_err(fault_of);
                let distance = point(from)?.distance(&origin);
                Ok(beyond(distance, metres(scale)?, metres(offset)?))
            }
            ("datesApart", [origin, scale, offset, _, from]) => {
                let origin = show(origin);
                let now = self.segment.of.0.now;
                let origin =
                    date_math::resolve(&origin, DEFAULT_DATE_FORMAT, now, false, &Zone::UTC)
                        .map_err(fault_of)?;
                let from = moment(from)?;
                let distance = from.abs_diff(origin);
                Ok(beyond(
                    distance.as_(),
                    length("scale", scale)?,
                    length("offset", offset)?,
                ))
            }
            ("termFreq", [field, word]) => {
                let count = self.word(field, word, |word, live| {
                    let doc = live.segment.doc.get();
                    let places = word.places(&live.segment.reader)?;
                    Ok(places.map_or(0.0, |mut places| {
                        if places.is_at(doc) {
                            places.count()
                        } else {
                            0.0
                        }
                    }))
                })?;
                Ok(Value::Int(count.as_()))
            }
            ("totalTermFreq", [field, word]) => {
                let count = self.word(field, word, |word, _| Ok(word.occurrences))?;
                Ok(Value::Long(count.as_()))
            }
            ("sumTotalTermFreq", [field]) => {
                let total = self.with_words(&show(field)).map_or(0, |path| {
                    stats_of(&self.segment.of.0.context(), &path).sum_total_term_freq
                });
                Ok(Value::Long(total.cast_signed()))
            }
            ("randomScore", [seed]) => {
                let place = self.segment.base + self.segment.doc.get();
                Ok(Value::Double(share(mix(
                    place.cast_signed(),
                    self.salted(seed)?,
                ))))
            }
            ("randomScore", [seed, field]) => self.random(seed, &show(field)),
            _ => Err(null()),
        }
    }

    /// The path of the field `name`, if it has words that the script may look up.
    fn with_words(&self, name: &str) -> Option<String> {
        let mappings = self.segment.of.0.searched();
        let field = fields::lookup(mappings, name)?;
        matches!(field, FieldType::Text(_) | FieldType::Keyword)
            .then(|| mappings.target(name).into_owned())
    }

    fn word(
        &self,
        field: &Value,
        word: &Value,
        count: impl Fn(&Word, &Self) -> tantivy::Result<f32>,
    ) -> Result<f32, Fault> {
        let Some(path) = self.with_words(&show(field)) else {
            return Ok(0.0);
        };
        let word = Word::new(&self.segment.of.0.context(), &path, &show(word));
        count(&word, self).map_err(|error| fault_of(IndexError::from(io::Error::other(error))))
    }

    /// The seed mixed with what tells the shard from others.
    fn salted(&self, seed: &Value) -> Result<i32, Fault> {
        let Value::Int(seed) = seed else {
            return Err(null());
        };
        let on = &*self.segment.of.0;
        let shard = i32::try_from(on.shard).unwrap_or(0);
        let salt = java_hash::hash(&on.meta.name).wrapping_shl(10) | shard;
        Ok(mix(*seed, salt))
    }

    /// A number from 0 to 1 that the first value of `field` decides.
    fn random(&self, seed: &Value, field: &str) -> Done {
        let salted = self.salted(seed)?;
        let field = self.segment.field(field)?;
        let values = field.values(&self.segment).map_err(fault_of)?;
        let values = items(&values).unwrap_or_default();
        let Some(first) = values.first() else {
            return Err(field.missing());
        };
        let hash = murmur3(show(first).as_bytes(), salted.cast_unsigned());
        Ok(Value::Double(share(hash)))
    }
}

fn number(of: &Value) -> Result<f64, Fault> {
    of.as_double().ok_or_else(null)
}

fn apart(from: Point, to: Point, is_plane: bool) -> Value {
    let distance = Distance {
        origin: to,
        is_plane,
        unit: 1.0,
    };
    Value::Double(distance.to(&from))
}

/// How much of `distance` is beyond `offset`, beside `scale`.
fn beyond(distance: f64, scale: f64, offset: f64) -> Value {
    let beyond = (distance - offset).max(0.0);
    Value::list(vec![Value::Double(beyond), Value::Double(scale)])
}

fn point(of: &Value) -> Result<Point, Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::Point(lat, lon) => Ok(Point {
                lat: *lat,
                lon: *lon,
            }),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

/// The milliseconds of a time value such as `7d`, which is a day if there is none.
fn length(name: &str, of: &Value) -> Result<f64, Fault> {
    let length = units::time_value(name, &show(of)).map_err(fault_of)?;
    let length = length.map_or(86_400_000, |length| length.as_millis());
    Ok(length.as_())
}

/// The milliseconds since 1970 of a date.
fn moment(of: &Value) -> Result<i64, Fault> {
    let Value::Object(object) = of else {
        return Err(null());
    };
    let Object::Time(time) = &**object else {
        return Err(null());
    };
    let at = time.instant().ok_or_else(null)?;
    at.millis()
}

fn unplaced(refusal: Refusal) -> Fault {
    let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refusal;
    thrown("OpenSearchParseException", why)
}
