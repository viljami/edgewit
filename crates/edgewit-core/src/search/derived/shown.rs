//! Derived fields in a hit: under its `fields`, and with what a query matched marked.

use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::Entry},
};

use serde_json::{Map, Value};
use tantivy::{DocAddress, SegmentOrdinal};

use super::{OnDocuments, OnShard, find, is_one};
use crate::{
    catalog::glob_matches,
    error::IndexError,
    mapping::{FieldType, Mappings, Properties, derived::type_named},
    search::{
        Target,
        compile::Context,
        highlight::{Highlight, Highlighter},
        now,
        request::SearchRequest,
    },
};

/// The derived fields that a request shows, on the segments that have hits.
#[derive(Default)]
pub struct OnHits(HashMap<(usize, SegmentOrdinal), Ready>);

/// Those on one segment.
struct Ready {
    /// Each with the name that it was asked for by.
    shown: Vec<(String, OnDocuments)>,
    marked: Vec<OnDocuments>,
}

impl OnHits {
    /// Adds the derived fields among the `fields` of `request` to those `shown` of the document `at` of the target with the
    /// number `target`.
    ///
    /// # Errors
    ///
    /// Those of the scripts, and OpenSearch's for a `format`.
    pub fn show(
        &mut self,
        request: &SearchRequest,
        target: (usize, &Target),
        at: DocAddress,
        shown: &mut Map<String, Value>,
    ) -> Result<(), IndexError> {
        let Some(ready) = self.ready(request, target, at.segment_ord)? else {
            return Ok(());
        };
        for (name, field) in &ready.shown {
            let values = field.shown(at.doc_id)?;
            if !values.is_empty() {
                shown.insert(name.clone(), values.into());
            }
        }
        Ok(())
    }

    /// Adds the values of the derived fields that are to be marked to `source`, those of the document `at`.
    ///
    /// # Errors
    ///
    /// Those of the scripts.
    pub fn mark(
        &mut self,
        request: &SearchRequest,
        target: (usize, &Target),
        at: DocAddress,
        source: &mut Map<String, Value>,
    ) -> Result<(), IndexError> {
        let Some(ready) = self.ready(request, target, at.segment_ord)? else {
            return Ok(());
        };
        for field in &ready.marked {
            source.insert(field.path().to_owned(), field.shown(at.doc_id)?.into());
        }
        Ok(())
    }

    fn ready(
        &mut self,
        request: &SearchRequest,
        (target, (meta, shard)): (usize, &Target),
        segment: SegmentOrdinal,
    ) -> Result<Option<&Ready>, IndexError> {
        if meta.mappings.derived.is_empty() {
            return Ok(None);
        }
        let ready = match self.0.entry((target, segment)) {
            Entry::Occupied(ready) => ready.into_mut(),
            Entry::Vacant(free) => {
                let searcher = shard.searcher();
                let reader = searcher.segment_reader(segment);
                let ctx = Context {
                    mappings: &meta.mappings,
                    ..Context::of((meta, shard), &searcher, now())
                };
                let on = |name: &str| {
                    let field = OnShard::of(&ctx, &meta.mappings.target(name))?;
                    Ok(field.map(|field| (name.to_owned(), field.on(reader))))
                };
                let marked = request.highlight.as_ref();
                let marked = marked.map(|asked| marked_in(asked, &meta.mappings));
                let marked = marked.transpose()?.unwrap_or_default();
                let marked = marked.into_iter().filter_map(|name| on(name).transpose());
                let shown = named(request, &meta.mappings)?.into_iter();
                let shown = shown.filter_map(|name| on(&name).transpose());
                let marked: Vec<(String, OnDocuments)> =
                    marked.collect::<Result<_, IndexError>>()?;
                free.insert(Ready {
                    shown: shown.collect::<Result<_, IndexError>>()?,
                    marked: marked.into_iter().map(|(_, field)| field).collect(),
                })
            }
        };
        Ok(Some(ready))
    }
}

/// The names by which the `fields` of `request` ask for derived fields. A pattern finds none of those inside an object.
fn named(request: &SearchRequest, mappings: &Mappings) -> Result<Vec<String>, IndexError> {
    let mut found: Vec<String> = Vec::new();
    for spec in &request.fields {
        let is_asked = |name: &String| {
            glob_matches(&spec.field, name) && is_one(mappings, &mappings.target(name))
        };
        let own: Vec<String> = if spec.field.contains('*') {
            let aliases = mappings.aliases().into_iter().map(|(name, _)| name);
            let all = mappings.derived.keys().cloned().chain(aliases);
            all.filter(is_asked).collect()
        } else {
            let all = std::iter::once(spec.field.clone());
            all.filter(is_asked).collect()
        };
        if let (Some(name), Some(_)) = (own.first(), &spec.format) {
            return Err(IndexError::illegal_argument(format!(
                "Field [{name}] of type [derived] doesn't support formats."
            )));
        }
        found.extend(
            own.into_iter()
                .filter(|name| !found.contains(name))
                .collect::<Vec<_>>(),
        );
    }
    Ok(found)
}

/// The derived fields that `asked` names, without a pattern.
fn marked_in<'a>(asked: &'a Highlight, mappings: &'a Mappings) -> Result<Vec<&'a str>, IndexError> {
    let mut found = Vec::new();
    for options in &asked.fields {
        let name = options.pattern.as_str();
        if !is_one(mappings, name) {
            continue;
        }
        let is_of_search = find(mappings, name).is_some_and(|(field, _)| field.of_search);
        if is_of_search && options.highlighter == Highlighter::Plain {
            let why = format!("Field [{name}] has no associated analyzer");
            return Err(IndexError::illegal_argument(why));
        }
        found.push(name);
    }
    Ok(found)
}

/// `mappings` with the derived fields that `asked` names as if the index had them, for what marks their words.
#[must_use]
pub fn to_mark<'a>(asked: &Highlight, mappings: &'a Mappings) -> Cow<'a, Mappings> {
    let names = asked.fields.iter().map(|options| options.pattern.as_str());
    as_mapped(names, mappings)
}

/// `mappings` with those of the derived fields `names` whose types are known as if the index had them.
pub fn as_mapped<'a, 'n>(
    names: impl Iterator<Item = &'n str>,
    mappings: &'a Mappings,
) -> Cow<'a, Mappings> {
    let mut known = Cow::Borrowed(mappings);
    if mappings.derived.is_empty() {
        return known;
    }
    for name in names {
        let Some((derived, inner)) = find(mappings, name) else {
            continue;
        };
        let kind = match inner {
            None => Some(&derived.kind),
            Some(inner) => derived.properties.as_ref().and_then(|all| all.get(inner)),
        };
        let Some(Ok(kind)) = kind.map(|kind| type_named(kind)) else {
            continue;
        };
        // An object is as a keyword that nothing is looked for in.
        let kind = if matches!(kind, FieldType::Object(_)) {
            FieldType::Keyword
        } else {
            kind
        };
        let known = known.to_mut();
        put(&mut known.properties, name, kind);
    }
    if let Cow::Owned(known) = &mut known {
        let analyzers = std::sync::Arc::clone(&known.analyzers);
        // Their analyzer is that of the index, which is there.
        let _ = known.bind(&analyzers);
    }
    known
}

fn put(properties: &mut Properties, path: &str, field: FieldType) {
    let Some((first, rest)) = path.split_once('.') else {
        properties.insert(path.to_owned(), field);
        return;
    };
    if !properties.contains_key(first) {
        properties.insert(first.to_owned(), FieldType::Object(Properties::new()));
    }
    if let Some(FieldType::Object(inner)) = properties.get_mut(first) {
        put(inner, rest, field);
    }
}
