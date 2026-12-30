//! The functions on a segment.

use edgewit_painless::value::{Value, show};
use tantivy::{DocId, Score, SegmentReader, TantivyError, query::Explanation};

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
        bm25::f32_of,
        column::{Columns, Num, objects::Objects},
        compile::Context,
        scripted::{OnSegment, Scripted},
        uncreated,
    },
};

/// Checks that `field`, which the index has, holds numbers, dates or booleans.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for any other field.
pub fn numeric(ctx: &Context<'_>, field: &str) -> Result<(), IndexError> {
    let failed = |why: &str| uncreated::refused(ctx, why);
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
    pub fn open(
        values: &Values<'_>,
        path: &str,
        dates: Option<Unit>,
    ) -> tantivy::Result<Option<Self>> {
        Ok(values.in_millis(path, dates)?.map(Self))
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
    /// The script, and how the request shows it.
    Script(Scripted, String),
}

/// A [`Source`] on a segment.
pub enum Leaf {
    One,
    FieldValue(FieldValue, Numbers),
    Random(random::OnShard, random::OnSegment),
    Decay(decay::OnShard, decay::OnSegment),
    Script(Box<OnSegment>, String),
}

/// Whose values the functions read in a segment.
pub enum Values<'a> {
    Documents(&'a SegmentReader),
    /// The objects of a `nested` field, as if they were documents.
    Objects(&'a SegmentReader, &'a Objects),
}

impl Values<'_> {
    /// Those of `path`; `None` when it is not known which are whose.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(&self, path: &str) -> tantivy::Result<Option<Columns>> {
        match self {
            Self::Documents(reader) => Columns::open(reader, path).map(Some),
            Self::Objects(reader, objects) => {
                objects.columns(reader, path, Columns::open(reader, path)?)
            }
        }
    }

    /// [`Self::open`] with dates, which count in `dates`, in milliseconds.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn in_millis(&self, path: &str, dates: Option<Unit>) -> tantivy::Result<Option<Columns>> {
        let columns = self.open(path)?;
        Ok(match (columns, dates) {
            (Some(columns), Some(stored)) => Some(columns.dates(stored, Unit::Millis)?),
            (columns, _) => columns,
        })
    }
}

impl Source {
    /// Whether it reads nothing but values of fields.
    #[must_use]
    pub fn is_of_values(&self) -> bool {
        match self {
            Self::Random(random) => random.is_of_values(),
            Self::Script(..) => false,
            _ => true,
        }
    }

    /// The function on the values of a segment; `None` when it is not known which are whose.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(&self, values: &Values<'_>) -> tantivy::Result<Option<Leaf>> {
        Ok(match self {
            Self::One => Some(Leaf::One),
            Self::FieldValue(value) => value
                .open(values)?
                .map(|numbers| Leaf::FieldValue(value.function.clone(), numbers)),
            Self::Random(random) => random
                .open(values)?
                .map(|segment| Leaf::Random(random.clone(), segment)),
            Self::Decay(decay) => decay
                .open(values)?
                .map(|segment| Leaf::Decay(decay.clone(), segment)),
            Self::Script(script, shown) => match values {
                Values::Documents(reader) => {
                    let script = Box::new(script.on_documents(reader));
                    Some(Leaf::Script(script, shown.clone()))
                }
                Values::Objects(..) => None,
            },
        })
    }

    /// The function on the documents of a segment.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn on_documents(&self, reader: &SegmentReader) -> tantivy::Result<Leaf> {
        let leaf = self.open(&Values::Documents(reader))?;
        leaf.ok_or_else(|| TantivyError::InternalError("a document has its values".to_owned()))
    }
}

impl Leaf {
    /// What the function gives `doc`, which its query gives `score`.
    ///
    /// # Errors
    ///
    /// Those of [`FieldValue::score`], or of reading the index.
    pub fn score(&self, doc: DocId, score: Score) -> tantivy::Result<f64> {
        Ok(match self {
            Self::One => 1.0,
            Self::FieldValue(value, numbers) => value.score(numbers, doc)?,
            Self::Random(random, segment) => random.score(segment, doc)?,
            Self::Decay(decay, segment) => decay.score(segment, doc),
            Self::Script(script, _) => {
                let given = script.run(doc, score.into())?;
                let given = given.as_double().unwrap_or_default();
                if given < 0.0 {
                    let given = show(&Value::Double(given));
                    let why = format!(
                        "script score function must not produce negative scores, but got: [{given}]"
                    );
                    return Err(IndexError::illegal_argument(why).into());
                }
                given
            }
        })
    }

    /// The function named `name` as `_explain` shows it for `doc`, which its query gives the score of `query`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::score`].
    pub fn explain(
        &self,
        doc: DocId,
        query: &Explanation,
        name: Option<&str>,
    ) -> tantivy::Result<Explanation> {
        let score = self.score(doc, query.value())?;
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
            Self::Script(_, shown) => {
                let shown =
                    format!("script score function{called}, computed with script:\"{shown}\"");
                let mut from = Explanation::new("_score: ", query.value());
                from.add_detail(query.clone());
                let mut explained = Explanation::new_with_string(shown, f32_of(score));
                explained.add_detail(from);
                explained
            }
        })
    }
}
