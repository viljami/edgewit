//! The documents in a `more_like_this` query. One of an index is read by the server before the search runs, on whatever node
//! it is ([`Item::request`]), and its words go with the request ([`found`]). One that is only in the request, and names no
//! index, is split into words here, as the index would split it.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::choose::{Counted, Skipped};
use crate::{
    catalog::glob_matches,
    document::Rules,
    error::IndexError,
    java_hash,
    search::compile::Context,
    term_vectors::{self, Asked, Request, request::Places},
};

/// The words of each field of a document, and how often each is there.
pub type FieldWords = BTreeMap<String, BTreeMap<String, u64>>;

/// A document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    /// `None`: in the index that is searched.
    pub index: Option<String>,
    pub id: Option<String>,
    /// A document that is only in the request.
    pub document: Option<Map<String, Value>>,
    /// Names and patterns. `None`: those of the query, or all for a document that is only in the request.
    pub fields: Option<Vec<String>>,
    pub analyzers: BTreeMap<String, String>,
    pub routing: Option<String>,
    pub version: Option<i64>,
    pub version_type: Option<String>,
    /// What the server found, if it looked.
    pub found: Option<Result<Found, IndexError>>,
}

/// The words of a document, by the index that it is in; an empty name stands for the one that the item names.
pub type Found = BTreeMap<String, FieldWords>;

impl Item {
    /// What to ask for the words of the document; `None` when they are only in the request, for the index that is searched.
    #[must_use]
    pub fn request(&self) -> Option<Request> {
        if self.index.is_none() && self.id.is_none() {
            return None;
        }
        let fields = match (&self.fields, &self.document) {
            (Some(fields), _) => Some(fields.clone()),
            (None, Some(_)) => None,
            (None, None) => Some(vec!["*".to_owned()]),
        };
        let mut asked = Asked {
            fields,
            analyzers: self.analyzers.clone(),
            document: self.document.clone(),
            places: Places {
                positions: false,
                offsets: false,
                payloads: false,
            },
            ..Asked::default()
        };
        asked.counts.of_fields = false;
        Some(Request {
            index: self.index.clone(),
            id: self.id.clone(),
            routing: self.routing.clone(),
            version: self.version,
            version_type: self.version_type.clone(),
            asked,
        })
    }

    /// The words of the document on the index of `ctx`; `None` when it is not there, or cannot be read.
    fn words(&self, ctx: &Context<'_>) -> Result<Option<FieldWords>, IndexError> {
        if let Some(found) = &self.found {
            let index = if self.index.is_some() { "" } else { ctx.index };
            return Ok(found.clone()?.remove(index));
        }
        let Some(document) = self.document.clone().filter(|_| self.index.is_none()) else {
            return Err(IndexError::illegal_argument(
                "[more_like_this] with a document of an index is not supported here by Edgewit",
            ));
        };
        let asked = Asked {
            fields: self.fields.clone(),
            analyzers: self.analyzers.clone(),
            document: Some(document),
            ..Asked::default()
        };
        // OpenSearch passes over a document that it cannot read.
        Ok(term_vectors::words(&Rules::for_query(ctx), ctx.mappings, &asked).ok())
    }
}

/// What the answer of `_termvectors` to [`Item::request`] tells: the index, and the words. `None` without a document.
#[must_use]
pub fn found(answer: &Value) -> Option<(String, Value)> {
    let fields = answer.get("term_vectors")?.as_object()?;
    let words = fields.iter().map(|(field, shown)| {
        let words = shown["terms"].as_object().into_iter().flatten();
        let words: Map<String, Value> = words
            .map(|(word, shown)| (word.clone(), shown["term_freq"].clone()))
            .collect();
        (field.clone(), Value::Object(words))
    });
    Some((
        answer["_index"].as_str()?.to_owned(),
        json!(words.collect::<Map<_, _>>()),
    ))
}

/// The words of each of `items` on the index of `ctx`. One that names no fields has those of the query, if it `names` any.
pub(super) fn words(
    ctx: &Context<'_>,
    items: &[Item],
    names: Option<&[String]>,
) -> Result<Vec<FieldWords>, IndexError> {
    let mut all = Vec::with_capacity(items.len());
    for item in items {
        let Some(mut words) = item.words(ctx)? else {
            continue;
        };
        if let (Some(names), None, None) = (names, &item.fields, &item.document) {
            words.retain(|field, _| names.iter().any(|name| glob_matches(name, field)));
        }
        all.push(words);
    }
    Ok(all)
}

/// The words of `liked` that are not `skipped`, counted together for each field.
pub(super) fn by_field(liked: Vec<FieldWords>, skipped: &Skipped<'_>) -> Vec<(String, Counted)> {
    let mut fields: Vec<(String, Counted)> = Vec::new();
    for (field, words) in liked.into_iter().flatten() {
        let at = fields.iter().position(|(name, _)| *name == field);
        let at = at.unwrap_or_else(|| {
            fields.push((field.clone(), Counted::default()));
            fields.len() - 1
        });
        for (word, times) in words {
            if !skipped.has(&field, &word) {
                fields[at].1.add(word, times);
            }
        }
    }
    java_hash::in_map_order(&mut fields, |(field, _)| field);
    fields
}

/// [`Found`] as a request brings it.
pub(super) fn read(value: &Value) -> Result<Found, IndexError> {
    serde_json::from_value(value.clone())
        .map_err(|err| IndexError::illegal_argument(err.to_string()))
}
