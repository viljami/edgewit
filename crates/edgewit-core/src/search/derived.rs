//! Derived fields (ADR 0503): a script gives their values for a document when a search asks for them. The index holds
//! nothing of them.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/derived/>

use edgewit_painless::value::{MapKind, Value as Given};
use tantivy::{DocId, SegmentReader};

use super::{
    compile::Context,
    scripted::{OnSegment, Scripted},
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{
        FieldType, Mappings,
        derived::{Derived, not_a, type_named},
    },
    painless::{self, Definition, For, left, value_of},
};

mod given;
mod guess;
pub mod query;
pub mod shown;
pub mod taken;
mod values;

pub use given::{on as given_in, to as given_to};

/// The derived field that `path` names, and which value of its objects if it names one below it. What the index has a
/// field for is none.
#[must_use]
pub fn find<'a>(mappings: &'a Mappings, path: &'a str) -> Option<(&'a Derived, Option<&'a str>)> {
    if mappings.derived.is_empty() || fields::lookup_in(&mappings.properties, path).is_some() {
        return None;
    }
    if let Some(field) = mappings.derived.get(path) {
        return Some((field, None));
    }
    let (first, inner) = path.split_once('.')?;
    let field = mappings.derived.get(first)?;
    (field.kind == "object").then_some((field, Some(inner)))
}

/// Whether a script gives the values of the field at `path`.
#[must_use]
pub fn is_one(mappings: &Mappings, path: &str) -> bool {
    find(mappings, path).is_some()
}

/// What scripts see of the field `name` with `doc`, if it is a derived one of the mapping: its type, but no value.
///
/// # Errors
///
/// OpenSearch's for a `text` field.
pub fn in_scripts(mappings: &Mappings, name: &str) -> Result<Option<FieldType>, IndexError> {
    let path = &*mappings.target(name);
    let Some((field, None)) = find(mappings, path).filter(|(field, _)| !field.of_search) else {
        return Ok(None);
    };
    match type_named(&field.kind)? {
        FieldType::Text(_) => Err(fields::fielddata_disabled(path)),
        kind => Ok(Some(kind)),
    }
}

/// The script of `field`.
///
/// # Errors
///
/// OpenSearch fails on a field without one, without a reason.
pub fn script(field: &Derived) -> Result<Definition, IndexError> {
    let missing = || IndexError::of(ErrorKind::NullPointerException, "");
    let script = field.script.as_ref().ok_or_else(missing)?;
    let script = painless::node(&script.to_string())?;
    painless::read_loosely(&script)?.ok_or_else(missing)
}

/// A derived field on a shard.
#[derive(Debug, Clone)]
pub struct OnShard {
    pub path: String,
    /// What its values are taken for.
    pub kind: FieldType,
    pub derived: Derived,
    /// The path of its values in the objects that the script gives.
    inner: Option<String>,
    script: Scripted,
    /// Whether a document for which it fails is no match.
    ignores: bool,
}

impl OnShard {
    /// The field that `path` names on the shard of `ctx`, if it is a derived one and its type is known.
    ///
    /// # Errors
    ///
    /// Those of its script, and OpenSearch's for a type that no derived field has.
    pub fn of(ctx: &Context<'_>, path: &str) -> Result<Option<Self>, IndexError> {
        let Some((derived, inner)) = find(ctx.mappings, path) else {
            return Ok(None);
        };
        let script = Scripted::on(ctx, &script(derived)?, For::Derived)?;
        let mut on = Self {
            path: path.to_owned(),
            kind: type_named(&derived.kind)?,
            inner: inner.map(str::to_owned),
            ignores: derived
                .ignore_malformed
                .unwrap_or(ctx.mappings.skips.malformed),
            derived: derived.clone(),
            script,
        };
        if let Some(inner) = inner {
            let known = derived.properties.as_ref().and_then(|all| all.get(inner));
            let Some(kind) = known
                .map(|kind| type_named(kind))
                .or_else(|| guess::kind(ctx, &on).transpose())
                .transpose()?
            else {
                return Ok(None);
            };
            on.kind = kind;
        }
        Ok(Some(on))
    }

    /// The field on the documents of a segment.
    #[must_use]
    pub fn on(&self, reader: &SegmentReader) -> OnDocuments {
        self.by(self.script.on_documents(reader))
    }

    /// The field on the documents that `script`, which is its own, runs on.
    #[must_use]
    pub fn by(&self, script: OnSegment) -> OnDocuments {
        OnDocuments {
            script,
            of: self.clone(),
        }
    }

    #[must_use]
    pub fn script(&self) -> Scripted {
        self.script.clone()
    }
}

/// A derived field on a segment.
pub struct OnDocuments {
    script: OnSegment,
    of: OnShard,
}

impl OnDocuments {
    /// The name of the field.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.of.path
    }

    /// The values of `doc`, as the script gives them. The time of the search does not count if this `is_after` it.
    ///
    /// # Errors
    ///
    /// Those of the script, and OpenSearch's for a text that should be an object.
    pub fn values(&self, doc: DocId, is_after: bool) -> Result<Vec<Given>, IndexError> {
        let emitted = self.script.emitted(doc, is_after)?;
        let Some(inner) = &self.of.inner else {
            return Ok(emitted);
        };
        let mut found = Vec::new();
        for value in emitted {
            let text = match &value {
                Given::Null => continue,
                Given::Text(text) => text,
                other => return Err(not_a(&values::class(other), "java.lang.String")),
            };
            match guess::object(text) {
                Ok(object) => match guess::at(&object, inner) {
                    Some(serde_json::Value::Array(items)) => {
                        found.extend(items.iter().map(|item| value_of(item, MapKind::Hash)));
                    }
                    Some(one) => found.push(value_of(one, MapKind::Hash)),
                    None => found.push(Given::Null),
                },
                Err(_) if self.of.ignores => {}
                Err(error) => return Err(error),
            }
        }
        Ok(found)
    }

    /// The values of `doc` as JSON for an index in memory, whose field has the type of this one; none for a document that has
    /// to be left out.
    ///
    /// # Errors
    ///
    /// Those of [`Self::values`], and OpenSearch's for a value that is not of the type.
    pub fn indexed(&self, doc: DocId) -> Result<Vec<serde_json::Value>, IndexError> {
        let read = || {
            let given = self.values(doc, false)?;
            let given = given.iter().filter(|value| !value.is_null());
            let is_inner = self.of.inner.is_some();
            let read = given.map(|value| values::indexed(&self.of.kind, value, is_inner));
            Ok(read.collect::<Result<Vec<_>, IndexError>>()?.into_iter())
        };
        match read() {
            Ok(values) => Ok(values.flatten().collect()),
            Err(_) if self.of.ignores => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// The values of `doc` as `fields` shows them.
    ///
    /// # Errors
    ///
    /// Those of [`Self::values`].
    pub fn shown(&self, doc: DocId) -> Result<Vec<serde_json::Value>, IndexError> {
        let given = self.values(doc, true)?;
        let is_inner = self.of.inner.is_some();
        let format = self.of.derived.format.as_deref();
        let shown = given.iter().map(|value| match self.of.kind {
            FieldType::Date(_) => values::date(value, format, is_inner),
            FieldType::GeoPoint => values::point(value),
            _ => left(value),
        });
        shown.collect()
    }
}

#[cfg(test)]
mod tests;
