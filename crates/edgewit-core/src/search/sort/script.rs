//! A sort by what a script gives for each document, or for some of its objects (ADR 0488).

use edgewit_painless::value::Value;
use tantivy::{DocId, SegmentReader};

use super::{
    Key, SortField, SortKind, nested,
    resolve::On,
    values::{self, Values},
};
use crate::{
    error::{ErrorKind, IndexError},
    geo::Point,
    painless::{Definition, For},
    search::{
        column::Num,
        compile::Context,
        request::{SortScript, SortSpec},
        scripted::{self, OnSegment, Scripted},
    },
    stop,
};

/// The script of an entry.
#[derive(Debug, Clone)]
pub struct Scripting {
    definition: Definition,
    gives: For,
    needs_score: bool,
    /// Once it is ready for a shard.
    on: Option<Scripted>,
}

impl PartialEq for Scripting {
    fn eq(&self, other: &Self) -> bool {
        self.definition == other.definition && self.gives == other.gives
    }
}

/// The entry `spec`, which sorts by what `script` gives.
pub(super) fn field(
    on: &On<'_>,
    spec: &SortSpec,
    script: &SortScript,
) -> Result<SortField, IndexError> {
    let gives = if script.is_text {
        For::StringSort
    } else {
        For::NumberSort
    };
    let definition = on
        .meta
        .map(|meta| scripted::found(&script.definition, &meta.scripts));
    let definition = definition.unwrap_or_else(|| Ok(script.definition.clone()))?;
    let ready = definition.ready(gives)?;
    nested::check(on, spec)?;
    Ok(SortField {
        spec: spec.clone(),
        kind: if script.is_text {
            SortKind::Keyword
        } else {
            SortKind::Double
        },
        // That of a document without the objects that count.
        missing: if script.is_text {
            Key::Text(None)
        } else {
            Key::Double(f64::MAX)
        },
        dates: None,
        is_mapped: false,
        picked: None,
        script: Some(Scripting {
            definition,
            gives,
            needs_score: scripted::needs_score(&ready),
            on: None,
        }),
        masks: None,
    })
}

impl Scripting {
    /// Whether the script looks at the score of a document.
    pub(super) fn needs_score(&self) -> bool {
        self.needs_score
    }

    /// Makes the script ready for the documents of `ctx`.
    pub(super) fn on(&mut self, ctx: &Context<'_>) -> Result<(), IndexError> {
        self.on = Some(Scripted::on(ctx, &self.definition, self.gives)?);
        Ok(())
    }

    /// The script on a segment.
    pub(super) fn open(&self, reader: &SegmentReader) -> Option<OnSegment> {
        self.on.as_ref().map(|on| on.on_documents(reader))
    }
}

/// What `script` gives `doc`, which has `score`. A failure ends the search.
pub(super) fn key(script: &OnSegment, doc: DocId, score: f32) -> Option<Key> {
    if stop::late() {
        return None;
    }
    match script.run(doc, score.into()).and_then(|value| of(&value)) {
        Ok(key) => Some(key),
        Err(error) => {
            stop::fail(error);
            None
        }
    }
}

fn of(value: &Value) -> Result<Key, IndexError> {
    match value {
        Value::Double(number) => Ok(Key::Double(*number)),
        Value::Text(text) => Ok(Key::Text(Some(text.to_string()))),
        _ => {
            let why = "Cannot invoke \"java.lang.CharSequence.length()\" because \"text\" is null";
            Err(IndexError::of(ErrorKind::NullPointerException, why))
        }
    }
}

/// The key of a document whose objects `docs` count.
pub(super) fn of_objects(field: &SortField, script: &OnSegment, docs: &[DocId]) -> Option<Key> {
    let keys = docs.iter().filter_map(|&doc| key(script, doc, 0.0));
    values::key(field, &Given(keys.collect()))
}

/// The keys of several objects.
struct Given(Vec<Key>);

impl Values for Given {
    fn numbers(&self) -> impl Iterator<Item = Num> {
        self.0.iter().filter_map(Key::number)
    }

    fn texts(&self) -> impl Iterator<Item = String> {
        self.0.iter().filter_map(|key| match key {
            Key::Text(text) => text.clone(),
            _ => None,
        })
    }

    fn places(&self) -> impl Iterator<Item = Point> {
        std::iter::empty()
    }
}
