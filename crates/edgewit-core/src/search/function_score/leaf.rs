//! The functions on a segment.

use tantivy::{DocId, SegmentReader, query::Explanation};

use super::{
    decay,
    field_value::{self, FieldValue},
    random,
};
use crate::{
    error::IndexError,
    fields,
    mapping::FieldType,
    moment::Unit,
    search::{
        column::{Columns, Num},
        compile::{Context, shard_error},
    },
};

/// Checks that `field`, which the index has, holds numbers, dates or booleans.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for any other field.
pub fn numeric(ctx: &Context<'_>, field: &str) -> Result<(), IndexError> {
    let failed = |why: &str| shard_error(ctx, format!("failed to create query: {why}"));
    let kind =
        fields::with_doc_values(ctx.mappings, field).map_err(|error| failed(&error.reason))?;
    match kind {
        Some(
            FieldType::Long
            | FieldType::Integer
            | FieldType::Short
            | FieldType::Byte
            | FieldType::UnsignedLong
            | FieldType::Double
            | FieldType::Float
            | FieldType::HalfFloat
            | FieldType::ScaledFloat(_)
            | FieldType::Date(_)
            | FieldType::DateNanos(_)
            | FieldType::Boolean,
        )
        | None => Ok(()),
        Some(kind) => Err(failed(&format!(
            "field [{field}] of type [{}] holds no numbers",
            fields::mapped_name(ctx.mappings, field, kind)
        ))),
    }
}

/// The numbers of a field in a segment.
#[derive(Default)]
pub struct Numbers(Columns);

impl Numbers {
    /// Those of `path`, whose dates count in `dates`; they are read in milliseconds.
    pub fn open(reader: &SegmentReader, path: &str, dates: Option<Unit>) -> tantivy::Result<Self> {
        Columns::in_millis(reader, path, dates).map(Self)
    }

    /// Those of `doc` from the least, a boolean as 0 or 1.
    pub fn of(&self, doc: DocId) -> Vec<f64> {
        let numbers = self.0.numbers(doc).map(Num::as_f64);
        let flags = self.0.bools(doc).map(|flag| f64::from(u8::from(flag)));
        let mut all: Vec<f64> = numbers.chain(flags).collect();
        all.sort_by(f64::total_cmp);
        all
    }
}

/// What a function gives a document on a shard, before its weight.
#[derive(Debug, Clone)]
pub enum Source {
    One,
    FieldValue(field_value::OnShard),
    Random(random::OnShard),
    Decay(decay::OnShard),
}

/// A [`Source`] on a segment.
pub enum Leaf {
    One,
    FieldValue(FieldValue, Numbers),
    Random(random::OnShard, random::OnSegment),
    Decay(decay::OnShard, decay::OnSegment),
}

impl Source {
    pub fn open(&self, reader: &SegmentReader) -> tantivy::Result<Leaf> {
        Ok(match self {
            Self::One => Leaf::One,
            Self::FieldValue(value) => {
                Leaf::FieldValue(value.function.clone(), value.open(reader)?)
            }
            Self::Random(random) => Leaf::Random(random.clone(), random.open(reader)?),
            Self::Decay(decay) => Leaf::Decay(decay.clone(), decay.open(reader)?),
        })
    }
}

impl Leaf {
    /// What the function gives `doc`.
    ///
    /// # Errors
    ///
    /// Those of [`FieldValue::score`], or of reading the index.
    pub fn score(&self, doc: DocId) -> tantivy::Result<f64> {
        Ok(match self {
            Self::One => 1.0,
            Self::FieldValue(value, numbers) => value.score(numbers, doc)?,
            Self::Random(random, segment) => random.score(segment, doc)?,
            Self::Decay(decay, segment) => decay.score(segment, doc),
        })
    }

    /// The function named `name` as `_explain` shows it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::score`].
    pub fn explain(&self, doc: DocId, name: Option<&str>) -> tantivy::Result<Explanation> {
        let score = self.score(doc)?;
        let called = name.map(|name| format!("(_name: {name})"));
        let called = called.unwrap_or_default();
        let argument = name.map(|name| format!(", _name: {name}"));
        let argument = argument.unwrap_or_default();
        Ok(match self {
            Self::One => Explanation::new_with_string(
                format!("constant score 1.0{called} - no function provided"),
                1.0,
            ),
            Self::FieldValue(value, _) => value.explain(score, &called),
            Self::Random(random, _) => random.explain(score, &argument),
            Self::Decay(decay, segment) => decay.explain(segment, doc, &argument),
        })
    }
}
