//! Sort keys of hits (spec §5): by field, `_score`, `_doc` or `_index`, with OpenSearch's missing values and sort
//! values. A multi-valued field sorts by its smallest value ascending and its largest descending, unless `mode` says
//! otherwise.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/>

use std::{cmp::Ordering, sync::Arc};

use serde_json::Value;

use super::{
    column::Num,
    compile::Context,
    derived,
    request::{Missing, SortMode, SortSpec},
};
use crate::{
    aggs::zone::Zone,
    catalog::IndexMeta,
    date_math,
    error::{ErrorKind, IndexError},
    mapping::Mappings,
    moment::Unit,
    restrict::Masked,
};

mod distance;
mod keys;
mod mode;
mod nested;
mod resolve;
mod script;
mod values;
pub mod written;

pub use keys::SegmentKeys;
pub use nested::{Documents, Picked, pick};
pub(super) use resolve::single;
pub(crate) use resolve::{java_text as text_of, unsigned_key};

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
    /// An `unsigned_long`. Last, because nodes send each other keys by their place here.
    Unsigned(u64),
}

impl Key {
    /// The number a field's value sorts by.
    pub(super) fn number(&self) -> Option<Num> {
        match self {
            Self::Long(n) => Some(Num::Int(*n)),
            Self::Unsigned(n) => Some(Num::of(*n)),
            Self::Double(n) => Some(Num::Float(*n)),
            _ => None,
        }
    }

    /// Where a key goes among keys of other kinds.
    fn place(&self) -> u8 {
        match self {
            Self::Text(None) => 0,
            Self::Text(Some(_)) => 2,
            _ => 1,
        }
    }
}

/// How a sort entry orders its keys: all that a node needs to know to merge those of others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Order {
    pub descending: bool,
    /// Whether a document without a text goes before the others.
    pub missing_first: bool,
}

impl Order {
    /// Orders two keys of a sort entry, in the order hits come out.
    #[must_use]
    pub fn compare(self, a: &Key, b: &Key) -> Ordering {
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
                    (None, Some(_)) if self.missing_first => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) if self.missing_first => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                };
            }
            // An index may hold the field as one type of number and another as another, or one as text or not at all:
            // nothing, numbers, then text.
            (a, b) => match (a.number(), b.number()) {
                (Some(a), Some(b)) => a.compare(b),
                _ => a.place().cmp(&b.place()),
            },
        };
        self.directed(natural)
    }

    fn directed(self, ordering: Ordering) -> Ordering {
        if self.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }
}

/// How one sort entry reads and orders values on a shard.
#[derive(Debug, Clone, PartialEq)]
pub struct SortField {
    pub spec: SortSpec,
    pub kind: SortKind,
    /// The key of a document without a value.
    pub missing: Key,
    /// For a field of dates, how they are read.
    pub dates: Option<Dates>,
    /// Whether the mappings have the field. One that they lack has no values, also when its column does: field-level
    /// security may hide it.
    pub is_mapped: bool,
    /// The keys of a field that sorts by the values of some objects, made before the documents are collected.
    pub picked: Option<Arc<Picked>>,
    /// For `_script`, what gives the keys.
    pub script: Option<script::Scripting>,
    /// What masks the user's view of the values: the sort is by what the user sees.
    pub masks: Option<Masked>,
}

/// How a sort reads a field of dates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dates {
    /// The field's own, which a text in `search_after` is in.
    pub format: String,
    /// What the field counts, as such a text does.
    pub stored: Unit,
    /// What the sort counts.
    pub wanted: Unit,
}

impl Dates {
    /// A `search_after` value: a number as it is, and anything else in the field's format.
    fn after(&self, value: &Value) -> Result<i64, IndexError> {
        if let Value::Number(number) = value {
            return Ok(resolve::long(number));
        }
        let text = resolve::java_text(value);
        if text.starts_with("now") {
            return Err(IndexError::parse("could not read the current timestamp"));
        }
        let moment = date_math::moment(&text, &self.format, 0, false, &Zone::UTC)?;
        self.stored.count(moment)
    }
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
    /// `unsigned_long`: a missing value sorts as `u64::MAX` or 0.
    Unsigned,
    Double,
    /// A `float`: its values render at `f32` precision.
    Float,
    /// How far a `geo_point` is from the places of [`SortSpec::away`].
    Distance,
}

impl SortKind {
    /// Whether the values are numbers, dates and booleans included.
    #[must_use]
    pub fn numeric(self) -> bool {
        matches!(
            self,
            Self::Long | Self::Int | Self::Unsigned | Self::Double | Self::Float
        )
    }
}

/// The `mode` of an entry that gives none.
pub(super) fn best(descending: bool) -> SortMode {
    if descending {
        SortMode::Max
    } else {
        SortMode::Min
    }
}

impl SortField {
    /// The sort entries of a request for one shard of the index `meta`.
    ///
    /// # Errors
    ///
    /// `query_shard_exception` "No mapping found for [f] in order to sort on" for a field the mappings lack, unless
    /// `unmapped_type` gives it a type; OpenSearch's for a parameter that does not fit the field.
    pub fn resolve(specs: &[SortSpec], meta: &IndexMeta) -> Result<Vec<Self>, IndexError> {
        // One by a derived field is one by a field of its type that no document has.
        let names = specs.iter().map(|spec| spec.field.as_str());
        let mappings = derived::shown::as_mapped(names, &meta.mappings);
        let on = resolve::On {
            mappings: &mappings,
            index: &meta.name,
            uuid: &meta.uuid,
            meta: Some(meta),
            documents: true,
            allows_unmapped: meta.settings.query_rules().allows_unmapped,
            masks: meta.masked_fields.as_ref(),
        };
        specs.iter().map(|spec| on.field(spec)).collect()
    }

    /// The sort entries `specs` for the objects that `ctx` runs on.
    ///
    /// # Errors
    ///
    /// Those of [`Self::resolve`].
    pub fn of_objects(specs: &[SortSpec], ctx: &Context<'_>) -> Result<Vec<Self>, IndexError> {
        let on = resolve::On {
            mappings: ctx.mappings.shown(),
            index: ctx.index,
            uuid: ctx.uuid,
            meta: Some(ctx.names.meta),
            documents: false,
            allows_unmapped: ctx.rules.allows_unmapped,
            masks: ctx.names.meta.masked_fields.as_ref(),
        };
        specs.iter().map(|spec| on.field(spec)).collect()
    }

    /// The entries `specs`, which order the documents of an index with `mappings`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::resolve`].
    pub fn kept(specs: &[SortSpec], mappings: &Mappings) -> Result<Vec<Self>, IndexError> {
        let on = resolve::On {
            mappings,
            index: "",
            uuid: "",
            meta: None,
            documents: true,
            allows_unmapped: true,
            masks: None,
        };
        specs.iter().map(|spec| on.field(spec)).collect()
    }

    /// Whether it looks at the scores of the documents.
    #[must_use]
    pub fn needs_score(&self) -> bool {
        let script = self.script.as_ref();
        self.kind == SortKind::Score || script.is_some_and(script::Scripting::needs_score)
    }

    /// Whether this entry orders documents as `other` does.
    fn orders_as(&self, other: &Self) -> bool {
        let mode = |of: &Self| of.spec.mode.unwrap_or(best(of.spec.descending));
        let units = |of: &Self| of.dates.as_ref().map(|dates| (dates.stored, dates.wanted));
        self.kind == other.kind
            && self.spec.field == other.spec.field
            && self.spec.descending == other.spec.descending
            && self.missing == other.missing
            // A keyword that is missing is no key of its own.
            && (self.kind.numeric() || self.spec.missing == other.spec.missing)
            && mode(self) == mode(other)
            && units(self) == units(other)
            && [self, other].iter().all(|of| of.is_mapped && of.picked.is_none() && of.masks.is_none())
    }

    /// Whether the documents of an index that keeps them in the order `kept` come as `fields` sorts them.
    #[must_use]
    pub fn follow(kept: &[Self], fields: &[Self]) -> bool {
        let mut kept = kept.iter();
        for field in fields {
            if matches!(field.kind, SortKind::Doc | SortKind::ShardDoc) {
                return !field.spec.descending;
            }
            if !kept.next().is_some_and(|kept| kept.orders_as(field)) {
                return false;
            }
        }
        true
    }

    /// Whether a document sorts by its smallest value ascending, or its largest descending.
    #[must_use]
    pub fn by_best(&self) -> bool {
        self.spec
            .mode
            .is_none_or(|mode| mode == best(self.spec.descending))
    }

    /// Orders two keys of this entry, in the order hits come out.
    #[must_use]
    pub fn compare(&self, a: &Key, b: &Key) -> Ordering {
        self.order().compare(a, b)
    }

    /// How this entry orders its keys.
    #[must_use]
    pub fn order(&self) -> Order {
        Order {
            descending: self.spec.descending,
            missing_first: self.spec.missing == Missing::First,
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
            SortKind::Long | SortKind::Int => Key::Long(match &self.dates {
                Some(dates) if !value.is_null() => dates.after(value)?,
                _ => number().and_then(|n| n.as_i64()).ok_or_else(bad)?,
            }),
            SortKind::Unsigned => Key::Unsigned(resolve::unsigned_key(
                value,
                ErrorKind::IllegalArgumentException,
            )?),
            SortKind::Doc | SortKind::ShardDoc => {
                Key::Doc(number().and_then(|n| n.as_u64()).ok_or_else(bad)?)
            }
            SortKind::Double | SortKind::Float | SortKind::Distance => match value.as_str() {
                Some("Infinity") => Key::Double(f64::INFINITY),
                Some("-Infinity") => Key::Double(f64::NEG_INFINITY),
                Some("NaN") => Key::Double(f64::NAN),
                _ => {
                    let value = number().and_then(|n| n.as_f64()).ok_or_else(bad)?;
                    // A page shows a `float` by its shortest text, which names the `f32`.
                    Key::Double(if self.kind == SortKind::Float {
                        resolve::single(value)
                    } else {
                        value
                    })
                }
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
            Key::Double(n) if n.is_nan() => Value::from("NaN"),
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
            Key::Unsigned(n) | Key::Doc(n) => Value::from(*n),
            Key::Index(name) => Value::String(name.clone()),
        }
    }
}

/// The `_score` of a hit as JSON: Java writes one without an end as a text.
#[must_use]
pub fn hit_score(score: f32) -> Value {
    if score.is_infinite() {
        return "Infinity".into();
    }
    score_value(score)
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

#[cfg(test)]
mod tests;
