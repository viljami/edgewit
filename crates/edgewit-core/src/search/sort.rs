//! Sort keys of hits (spec §5): by field, `_score`, `_doc` or `_index`, with OpenSearch's missing values and sort
//! values. A multi-valued field sorts by its smallest value ascending and its largest descending.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use std::cmp::Ordering;

use serde_json::Value;
use tantivy::{DocId, SegmentReader};

use super::{
    column::{Columns, Num},
    request::SortSpec,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
};

/// One sort value of a hit.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Key {
    Long(i64),
    Double(f64),
    /// A keyword; `None` when the document has none.
    Text(Option<String>),
    Score(f32),
    Doc(u64),
    Index(String),
}

/// How one sort entry reads and orders values on a shard.
#[derive(Debug, Clone, PartialEq)]
pub struct SortField {
    pub spec: SortSpec,
    pub kind: SortKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKind {
    Score,
    Doc,
    /// `_shard_doc`: the document's place in the search, its shard's place among the targets and its doc id there,
    /// unique across every shard searched (a point in time's tie-breaker).
    ShardDoc,
    Index,
    Keyword,
    /// An `ip` field: its indexed texts sort as the addresses do, and show as addresses ([`crate::ip`]).
    Ip,
    /// `long` and `date`: a missing value sorts as `i64::MAX` (last ascending) or `i64::MIN`.
    Long,
    /// `integer`, `short`, `byte` and `boolean`: missing values as `i32::MAX` or `i32::MIN`.
    Int,
    Double,
    /// A `float`: its values render at `f32` precision.
    Float,
}

impl SortField {
    /// The sort entries of a request for one shard's mappings.
    ///
    /// # Errors
    ///
    /// `query_shard_exception` "No mapping found for [f] in order to sort on" for a field the mappings lack.
    pub fn resolve(
        specs: &[SortSpec],
        mappings: &Mappings,
        index: &str,
        uuid: &str,
    ) -> Result<Vec<Self>, IndexError> {
        specs
            .iter()
            .map(|spec| {
                let kind = match spec.field.as_str() {
                    "_score" => SortKind::Score,
                    "_doc" => SortKind::Doc,
                    "_shard_doc" => SortKind::ShardDoc,
                    "_index" => SortKind::Index,
                    path => match fields::lookup(mappings, path) {
                        Some(FieldType::Keyword) => SortKind::Keyword,
                        Some(FieldType::Ip) => SortKind::Ip,
                        Some(FieldType::GeoPoint) => {
                            return Err(IndexError::illegal_argument(
                                "can't sort on geo_point field without using specific sorting feature, like \
                                 geo_distance",
                            ));
                        }
                        Some(FieldType::Long | FieldType::Date(_)) => SortKind::Long,
                        Some(
                            FieldType::Integer
                            | FieldType::Short
                            | FieldType::Byte
                            | FieldType::Boolean,
                        ) => SortKind::Int,
                        Some(FieldType::Double) => SortKind::Double,
                        Some(FieldType::Text(_)) => return Err(fields::fielddata_disabled(path)),
                        Some(FieldType::Float) => SortKind::Float,
                        Some(FieldType::Object(_)) | None => {
                            return Err(IndexError {
                                index: Some(index.to_owned()),
                                index_uuid: Some(uuid.to_owned()),
                                ..IndexError::of(
                                    ErrorKind::QueryShardException,
                                    format!("No mapping found for [{path}] in order to sort on"),
                                )
                            });
                        }
                    },
                };
                Ok(Self {
                    spec: spec.clone(),
                    kind,
                })
            })
            .collect()
    }

    /// Orders two keys of this entry, in the order hits come out.
    #[must_use]
    pub fn compare(&self, a: &Key, b: &Key) -> Ordering {
        let natural = match (a, b) {
            (Key::Long(a), Key::Long(b)) => a.cmp(b),
            (Key::Double(a), Key::Double(b)) => a.total_cmp(b),
            (Key::Score(a), Key::Score(b)) => a.total_cmp(b),
            (Key::Doc(a), Key::Doc(b)) => a.cmp(b),
            (Key::Index(a), Key::Index(b)) => a.cmp(b),
            (Key::Text(a), Key::Text(b)) => {
                return match (a, b) {
                    (Some(a), Some(b)) => self.directed(a.as_bytes().cmp(b.as_bytes())),
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) if self.spec.missing_first => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) if self.spec.missing_first => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                };
            }
            _ => Ordering::Equal,
        };
        self.directed(natural)
    }

    fn directed(&self, ordering: Ordering) -> Ordering {
        if self.spec.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }

    /// The value missing documents sort as: last unless `missing: _first`.
    #[must_use]
    pub fn missing(&self) -> Key {
        let high = self.spec.descending == self.spec.missing_first;
        match self.kind {
            SortKind::Long => Key::Long(if high { i64::MAX } else { i64::MIN }),
            SortKind::Int => Key::Long(if high {
                i32::MAX.into()
            } else {
                i32::MIN.into()
            }),
            SortKind::Double | SortKind::Float => Key::Double(if high {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            }),
            _ => Key::Text(None),
        }
    }

    /// A `search_after` value as a key of this entry.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a value of the wrong kind.
    pub fn after(&self, value: &Value) -> Result<Key, IndexError> {
        let bad = || {
            IndexError::illegal_argument(format!(
                "Failed to parse search_after value for field [{}].",
                self.spec.field
            ))
        };
        let number = || match value {
            Value::Number(number) => Some(number.clone()),
            Value::String(text) => serde_json::from_str(text).ok(),
            _ => None,
        };
        Ok(match self.kind {
            SortKind::Ip => match value {
                Value::Null => Key::Text(None),
                other => Key::Text(Some(
                    other.as_str().and_then(crate::ip::encode).ok_or_else(bad)?,
                )),
            },
            SortKind::Keyword => match value {
                Value::Null => Key::Text(None),
                Value::String(text) => Key::Text(Some(text.clone())),
                other => Key::Text(Some(other.to_string())),
            },
            SortKind::Index => Key::Index(value.as_str().ok_or_else(bad)?.to_owned()),
            SortKind::Long | SortKind::Int => {
                Key::Long(number().and_then(|n| n.as_i64()).ok_or_else(bad)?)
            }
            SortKind::Doc | SortKind::ShardDoc => {
                Key::Doc(number().and_then(|n| n.as_u64()).ok_or_else(bad)?)
            }
            SortKind::Double | SortKind::Float => match value.as_str() {
                Some("Infinity") => Key::Double(f64::INFINITY),
                Some("-Infinity") => Key::Double(f64::NEG_INFINITY),
                _ => Key::Double(number().and_then(|n| n.as_f64()).ok_or_else(bad)?),
            },
            SortKind::Score => Key::Score(
                number()
                    .and_then(|n| n.as_f64())
                    .and_then(|n| n.to_string().parse().ok())
                    .ok_or_else(bad)?,
            ),
        })
    }

    /// A key as OpenSearch shows it in a hit's `sort`.
    #[must_use]
    pub fn render(&self, key: &Key) -> Value {
        match key {
            Key::Long(n) => Value::from(*n),
            Key::Double(n) if n.is_infinite() => {
                Value::String(if *n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned())
            }
            Key::Double(n) if self.kind == SortKind::Float => {
                let single: f32 = n.to_string().parse().unwrap_or(0.0);
                score_value(single)
            }
            Key::Double(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
            Key::Text(Some(text)) if self.kind == SortKind::Ip => {
                crate::ip::decode(text).map_or(Value::Null, Value::String)
            }
            Key::Text(text) => text.clone().map_or(Value::Null, Value::String),
            Key::Score(score) => score_value(*score),
            Key::Doc(n) => Value::from(*n),
            Key::Index(name) => Value::String(name.clone()),
        }
    }
}

/// An `f32` as JSON with its shortest decimal text (`1.3150668`, not the `f64` widening's digits), as Java writes it.
#[must_use]
pub fn score_value(score: f32) -> Value {
    java_text(score)
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

/// The shortest decimal text that reads back as `value`. When two such texts are equally close to `value`, Java's
/// `Float.toString` takes the one ending in an even digit, where Rust takes the other one.
fn java_text(value: f32) -> String {
    let shortest = value.to_string();
    let Some(last) = shortest.chars().last().and_then(|c| c.to_digit(10)) else {
        return shortest;
    };
    if !shortest.contains('.') || last % 2 == 0 {
        return shortest;
    }
    // A tie: the exact value lies halfway between `shortest` and its neighbour with the last digit one lower.
    let lower = format!("{}{}", &shortest[..shortest.len() - 1], last - 1);
    let digits = shortest.len() - shortest.find('.').unwrap_or(0);
    let exact = format!("{:.*}", digits + 60, f64::from(value));
    let halfway = format!("{lower}5");
    if exact.trim_end_matches('0') == halfway {
        lower
    } else {
        shortest
    }
}

/// The columns one segment needs for the field entries of a sort.
pub struct SegmentKeys {
    columns: Vec<Option<Columns>>,
    /// What `_shard_doc` adds to a document's doc id in its shard: the shard's place among the targets, in the high
    /// 32 bits.
    shard_base: u64,
}

impl SegmentKeys {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(fields: &[SortField], reader: &SegmentReader) -> tantivy::Result<Self> {
        let columns = fields
            .iter()
            .map(|field| match field.kind {
                SortKind::Score | SortKind::Doc | SortKind::ShardDoc | SortKind::Index => Ok(None),
                _ => Columns::open(reader, &field.spec.field).map(Some),
            })
            .collect::<tantivy::Result<_>>()?;
        Ok(Self {
            columns,
            shard_base: 0,
        })
    }

    /// These keys for a shard that is target `target` of the search, for `_shard_doc`.
    #[must_use]
    pub fn for_target(mut self, target: usize) -> Self {
        self.shard_base = u64::try_from(target).unwrap_or(u64::MAX) << 32;
        self
    }

    /// The keys of `doc`: `global` is its doc id across the shard, `index` the shard's index name.
    #[must_use]
    pub fn keys(
        &self,
        fields: &[SortField],
        doc: DocId,
        global: u64,
        score: f32,
        index: &str,
    ) -> Vec<Key> {
        fields
            .iter()
            .zip(&self.columns)
            .map(|(field, columns)| {
                key(
                    field,
                    columns.as_ref(),
                    doc,
                    self.shard_base | global,
                    score,
                    index,
                )
            })
            .collect()
    }

    /// The columns of the first field of the sort, when it reads any.
    #[must_use]
    pub fn first_columns(&self) -> Option<&Columns> {
        self.columns.first().and_then(Option::as_ref)
    }

    /// The key of `doc` for the first field of the sort alone, as [`keys`](Self::keys) gives it; `None` for no sort.
    #[must_use]
    pub fn first_key(
        &self,
        fields: &[SortField],
        doc: DocId,
        global: u64,
        score: f32,
        index: &str,
    ) -> Option<Key> {
        let field = fields.first()?;
        let columns = self.columns.first().and_then(Option::as_ref);
        Some(key(
            field,
            columns,
            doc,
            self.shard_base | global,
            score,
            index,
        ))
    }
}

/// The key of `doc` for `field`, read from its `columns`. `global` is the doc id across the shard, with the shard's
/// place among the targets in the high bits; `_doc` keeps only the low 32.
fn key(
    field: &SortField,
    columns: Option<&Columns>,
    doc: DocId,
    global: u64,
    score: f32,
    index: &str,
) -> Key {
    match (field.kind, columns) {
        (SortKind::Score, _) => Key::Score(score),
        (SortKind::Doc, _) => Key::Doc(global & u64::from(u32::MAX)),
        (SortKind::ShardDoc, _) => Key::Doc(global),
        (SortKind::Index, _) => Key::Index(index.to_owned()),
        (SortKind::Keyword | SortKind::Ip, Some(columns)) => {
            let texts = columns.texts(doc);
            let pick = if field.spec.descending {
                texts.into_iter().max()
            } else {
                texts.into_iter().min()
            };
            pick.map_or_else(|| field.missing(), |text| Key::Text(Some(text)))
        }
        (_, Some(columns)) => {
            let numbers = columns
                .numbers(doc)
                .chain(columns.bools(doc).map(|flag| Num::Int(i64::from(flag))));
            let pick = if field.spec.descending {
                numbers.max_by(|a, b| a.compare(*b))
            } else {
                numbers.min_by(|a, b| a.compare(*b))
            };
            match (pick, field.kind) {
                (None, _) => field.missing(),
                (Some(Num::Int(n)), SortKind::Long | SortKind::Int) => Key::Long(n),
                (Some(n), _) => Key::Double(n.as_f64()),
            }
        }
        (_, None) => field.missing(),
    }
}

#[cfg(test)]
mod tests;
