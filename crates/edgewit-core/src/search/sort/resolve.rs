//! What a `sort` entry reads on one index: the kind of its values and what a missing one sorts as, with OpenSearch's
//! errors for parameters that do not fit the field.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/sort/FieldSortBuilder.java>

use num_traits::AsPrimitive;
use serde_json::{Number, Value};

use super::{Dates, Key, SortField, SortKind, distance, nested, script};
use crate::{
    aggs::render::java_double,
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    fields, ip, java_number,
    mapping::{FieldType, Mappings},
    moment::Unit,
    restrict::Masked,
    search::{
        request::{Missing, NumericType, SortMode, SortSpec},
        unmapped,
    },
    unsigned::{self, Refusal},
};

/// The index a sort reads, for its errors.
pub(super) struct On<'a> {
    pub mappings: &'a Mappings,
    pub index: &'a str,
    pub uuid: &'a str,
    /// The index that has the scripts at hand.
    pub meta: Option<&'a IndexMeta>,
    /// Whether it sorts documents, which have no values of the fields in their `nested` objects.
    pub documents: bool,
    /// Whether a field that the index lacks may be named.
    pub(super) allows_unmapped: bool,
    pub masks: Option<&'a Masked>,
}

impl On<'_> {
    /// Whether what is sorted may have values of the field at `path` for `spec`.
    pub(super) fn has(&self, spec: &SortSpec, path: &str) -> bool {
        !self.documents || spec.among.is_some() || self.mappings.holds("", path)
    }

    pub(super) fn field(&self, spec: &SortSpec) -> Result<SortField, IndexError> {
        if let Some(away) = &spec.away {
            return distance::field(self, spec, away);
        }
        if let Some(script) = &spec.script {
            return script::field(self, spec, script);
        }
        let (kind, dates) = self.kind(spec)?;
        let is_mapped = fields::lookup(self.mappings, &spec.field).is_some();
        if is_mapped {
            nested::check(self, spec)?;
        }
        Ok(SortField {
            spec: SortSpec {
                field: self.mappings.target(&spec.field).into_owned(),
                ..spec.clone()
            },
            missing: missing(spec, kind)?,
            kind,
            dates,
            is_mapped: is_mapped && self.has(spec, &spec.field),
            picked: None,
            script: None,
            masks: self.masks.cloned(),
        })
    }

    /// What the values are, and how they are read when they are dates.
    fn kind(&self, spec: &SortSpec) -> Result<(SortKind, Option<Dates>), IndexError> {
        let path = spec.field.as_str();
        let unmapped;
        let field = match path {
            "_score" => return Ok((SortKind::Score, None)),
            // Its parameters are read, and mean nothing.
            "_doc" => return Ok((SortKind::Doc, None)),
            "_shard_doc" => return Ok((SortKind::ShardDoc, None)),
            "_index" => {
                self.check(spec, "_index", None)?;
                return Ok((SortKind::Index, None));
            }
            _ => match fields::with_doc_values(self.mappings, path)? {
                Some(FieldType::Object(_)) | None => {
                    unmapped = self.unmapped(spec)?;
                    &unmapped
                }
                Some(field) => field,
            },
        };
        let kind = kind_of(field);
        self.check(spec, field.name(), kind)?;
        let kind = kind.ok_or_else(|| {
            IndexError::illegal_argument(match field {
                FieldType::Binary(_) => "can't sort on binary field".to_owned(),
                FieldType::Hll(_) => "Sorting is not supported on [hll] fields".to_owned(),
                FieldType::Knn(_) => "knn vector field doesn't support this operation".to_owned(),
                _ => format!(
                    "can't sort on {} field without using specific sorting feature, like geo_distance",
                    field.name()
                ),
            })
        })?;
        let stored = Unit::of(field);
        let wanted = match spec.numeric_type {
            None | Some(NumericType::Long) => stored,
            Some(NumericType::Date | NumericType::Double) => Some(Unit::Millis),
            Some(NumericType::DateNanos) => Some(Unit::Nanos),
        };
        let dates = stored.zip(wanted).map(|(stored, wanted)| Dates {
            format: fields::date_format(field).to_owned(),
            stored,
            wanted,
        });
        let kind = match spec.numeric_type {
            None => kind,
            Some(NumericType::Long | NumericType::Date) if kind == SortKind::Unsigned => kind,
            Some(NumericType::DateNanos) if dates.is_none() => {
                return Err(IndexError::illegal_argument(
                    "trying to convert a known date time formatter to a nanosecond one, wrong field used?",
                ));
            }
            Some(NumericType::Long | NumericType::Date | NumericType::DateNanos) => SortKind::Long,
            Some(NumericType::Double) => SortKind::Double,
        };
        Ok((kind, dates))
    }

    /// The type `unmapped_type` gives a field the index lacks.
    fn unmapped(&self, spec: &SortSpec) -> Result<FieldType, IndexError> {
        let path = &spec.field;
        if !self.allows_unmapped {
            return Err(self.refuse(unmapped::reason(path)));
        }
        let Some(name) = &spec.unmapped_type else {
            return Err(self.refuse(format!("No mapping found for [{path}] in order to sort on")));
        };
        match FieldType::named(name) {
            Some(FieldType::Text(_)) => Err(fields::fielddata_disabled("__anonymous_text")),
            Some(FieldType::Object(_)) => Err(IndexError::illegal_argument(format!(
                "[unmapped_type] cannot be [{name}], which has no values to sort by"
            ))),
            Some(field) => Ok(field),
            None => Err(IndexError::illegal_argument(format!(
                "No mapper found for type [{name}]"
            ))),
        }
    }

    /// Refuses the parameters that only a number can have on a field of type `name`.
    fn check(&self, spec: &SortSpec, name: &str, kind: Option<SortKind>) -> Result<(), IndexError> {
        if kind.is_some_and(SortKind::numeric) {
            return Ok(());
        }
        if matches!(
            spec.mode,
            Some(SortMode::Sum | SortMode::Avg | SortMode::Median)
        ) {
            return Err(self
                .refuse("we only support AVG, MEDIAN and SUM on number based fields".to_owned()));
        }
        if spec.numeric_type.is_some() {
            return Err(self.refuse(format!(
                "[numeric_type] option cannot be set on a non-numeric field, got {name}"
            )));
        }
        Ok(())
    }

    pub(super) fn refuse(&self, reason: String) -> IndexError {
        IndexError {
            index: Some(self.index.to_owned()),
            index_uuid: Some(self.uuid.to_owned()),
            ..IndexError::of(ErrorKind::QueryShardException, reason)
        }
    }
}

/// How the values of `field` sort; `None` when they do not.
fn kind_of(field: &FieldType) -> Option<SortKind> {
    Some(match field {
        FieldType::Keyword => SortKind::Keyword,
        FieldType::Ip => SortKind::Ip,
        FieldType::Long | FieldType::Date(_) | FieldType::DateNanos(_) => SortKind::Long,
        FieldType::Integer | FieldType::Short | FieldType::Byte | FieldType::Boolean => {
            SortKind::Int
        }
        FieldType::UnsignedLong => SortKind::Unsigned,
        FieldType::Double | FieldType::ScaledFloat(_) => SortKind::Double,
        FieldType::Float | FieldType::HalfFloat => SortKind::Float,
        FieldType::GeoPoint
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::Range(_)
        | FieldType::Text(_)
        | FieldType::Object(_)
        | FieldType::Completion(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::FlatObject
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
        | FieldType::Knn(_)
        | FieldType::Alias(_)
        | FieldType::Multi(_) => {
            return None;
        }
    })
}

/// The key of a document without a value: the last one, or the first with `missing: _first`, unless `missing` gives
/// a value.
fn missing(spec: &SortSpec, kind: SortKind) -> Result<Key, IndexError> {
    let first = match &spec.missing {
        Missing::Last => false,
        Missing::First => true,
        Missing::As(value) => return given(value, kind),
    };
    let high = spec.descending == first;
    Ok(match kind {
        SortKind::Long => Key::Long(if high { i64::MAX } else { i64::MIN }),
        SortKind::Int => Key::Long(if high { i32::MAX } else { i32::MIN }.into()),
        SortKind::Unsigned => Key::Unsigned(if high { u64::MAX } else { 0 }),
        SortKind::Double | SortKind::Float | SortKind::Distance => Key::Double(if high {
            f64::INFINITY
        } else {
            f64::NEG_INFINITY
        }),
        _ => Key::Text(None),
    })
}

/// `value`, a `missing` that names no place, as a key of `kind`: a number narrowed as Java narrows it, a string read
/// as Java's `parseLong`, `parseInt`, `parseFloat` or `parseDouble` does.
fn given(value: &Value, kind: SortKind) -> Result<Key, IndexError> {
    let text = java_text(value);
    let number = value.as_number();
    let whole = |parsed: Option<i64>| parsed.ok_or_else(|| IndexError::number_format(&text));
    let decimal = |parsed: Option<f64>| {
        parsed.ok_or_else(|| {
            if text.trim_matches(|ch: char| ch <= ' ').is_empty() {
                IndexError::of(ErrorKind::NumberFormatException, "empty String")
            } else {
                IndexError::number_format(&text)
            }
        })
    };
    Ok(match (kind, number) {
        (SortKind::Long, Some(number)) => Key::Long(long(number)),
        (SortKind::Long, None) => Key::Long(whole(java_number::parse_long(&text))?),
        (SortKind::Int, Some(number)) => Key::Long(int(number).into()),
        (SortKind::Int, None) => Key::Long(whole(
            java_number::parse_long(&text).filter(|n| i32::try_from(*n).is_ok()),
        )?),
        (SortKind::Unsigned, _) => {
            Key::Unsigned(unsigned_key(value, ErrorKind::NumberFormatException)?)
        }
        (SortKind::Double | SortKind::Distance, Some(number)) => Key::Double(double(number)),
        (SortKind::Double | SortKind::Distance, None) => {
            Key::Double(decimal(java_number::parse_double(&text))?)
        }
        (SortKind::Float, Some(number)) => Key::Double(single(double(number))),
        (SortKind::Float, None) => {
            Key::Double(decimal(java_number::parse_float(&text).map(f64::from))?)
        }
        (SortKind::Keyword, _) => Key::Text(Some(text)),
        // OpenSearch reads the bytes of the text as an address, whatever they are.
        (SortKind::Ip, _) => Key::Text(Some(ip::encode(&text).ok_or_else(|| {
            IndexError::illegal_argument(format!("'{text}' is not an IP string literal."))
        })?)),
        // These always have a value.
        (SortKind::Score | SortKind::Doc | SortKind::ShardDoc | SortKind::Index, _) => {
            Key::Text(None)
        }
    })
}

/// `value` as the key of an `unsigned_long`, which holds no fraction.
///
/// # Errors
///
/// OpenSearch's for any other value, of the kind `no_number` for one that is no number.
pub(crate) fn unsigned_key(value: &Value, no_number: ErrorKind) -> Result<u64, IndexError> {
    let text = java_text(value);
    match unsigned::read(&text) {
        Ok(read) if read.fraction => Err(IndexError::illegal_argument(format!(
            "Value [{text}] has a decimal part"
        ))),
        Ok(read) => Ok(read.whole),
        Err(refusal) => {
            let kind = match refusal {
                Refusal::NoNumber => no_number,
                Refusal::OutOfRange => ErrorKind::IllegalArgumentException,
            };
            Err(IndexError::of(kind, unsigned::reason(&text, refusal)))
        }
    }
}

/// A string as it is, and a number or boolean as Java writes it.
pub(crate) fn java_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) if number.is_f64() => java_double(double(number)),
        other => other.to_string(),
    }
}

/// Java's `Number.longValue`: a fraction is cut, what is too large stops at the end, and a whole number past the end
/// of a long keeps its low bits.
pub(super) fn long(number: &Number) -> i64 {
    number
        .as_i64()
        .or_else(|| number.as_u64().map(AsPrimitive::as_))
        .unwrap_or_else(|| double(number).as_())
}

/// Java's `Number.intValue`: like [`long`], for an int.
fn int(number: &Number) -> i32 {
    if number.is_f64() {
        double(number).as_()
    } else {
        long(number).as_()
    }
}

fn double(number: &Number) -> f64 {
    number.as_f64().unwrap_or(f64::NAN)
}

/// `value` at the precision of a `float`.
pub(in crate::search) fn single(value: f64) -> f64 {
    let single: f32 = value.as_();
    f64::from(single)
}

#[cfg(test)]
mod tests;
