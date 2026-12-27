//! `text_embedding`: puts beside the texts of a document the vectors that a model makes of them, to search by meaning. A
//! text gets a vector, and a list of texts a list of `{"knn": vector}`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/text-embedding/>

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{
    Env, Flow, Step,
    texts::{Fields, Node, check, fields},
};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, java, models::Wish, unflatten},
    java_number,
    prune::Prune,
    search::sort::score_value,
};

/// What a processor puts beside a text.
#[derive(Debug, Clone, Copy)]
pub enum Makes {
    Vector,
    /// The words that stand for the text, without the weak ones.
    Words(Prune),
}

impl Makes {
    /// The field of each item of a list.
    const fn in_list(self) -> &'static str {
        match self {
            Self::Vector => "knn",
            Self::Words(_) => "sparse_encoding",
        }
    }

    const fn wish(self) -> Wish {
        match self {
            Self::Vector => Wish::Vector,
            Self::Words(_) => Wish::Words,
        }
    }

    /// Whether `value`, from a stored document, is one of these.
    fn is(self, value: &Value) -> bool {
        match self {
            Self::Vector => value.is_array(),
            Self::Words(_) => value.is_object(),
        }
    }

    /// What is kept of `answer`.
    fn kept(self, answer: Value) -> Result<Value, IndexError> {
        let (Self::Words(prune), Value::Object(words)) = (self, &answer) else {
            return Ok(answer);
        };
        let words = words.iter().map(|(word, weight)| {
            let weight = java_number::parse_float(&weight.to_string());
            (word.clone(), weight.unwrap_or_default())
        });
        let (strong, _) = prune.split(words.collect())?;
        let strong = strong.into_iter();
        Ok(strong
            .map(|(word, weight)| (word, score_value(weight)))
            .collect::<Map<_, _>>()
            .into())
    }
}

#[derive(Debug)]
struct Embedding {
    makes: Makes,
    model: String,
    fields: Fields,
    batch: usize,
    skip_existing: bool,
}

/// Parses `text_embedding`: `model_id`, `field_map`, `batch_size`, `skip_existing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and its error for a model or fields without a name.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    parse_for(config, |_| Ok(Makes::Vector))
}

/// Parses a processor with these options, and with those that `makes` reads.
///
/// # Errors
///
/// Those of [`parse`] and of `makes`.
pub fn parse_for(
    config: &mut Config,
    makes: impl FnOnce(&mut Config) -> Result<Makes, IndexError>,
) -> Result<Box<dyn Step>, IndexError> {
    let batch = config.int("batch_size", 1)?;
    let batch = usize::try_from(batch).ok().filter(|batch| *batch > 0);
    let batch = batch.ok_or_else(|| {
        config.error(
            Some("batch_size"),
            "[batch_size] batch size must be a positive integer",
        )
    })?;
    let model = config.string("model_id")?;
    let map = config.map("field_map")?;
    let skip_existing = config.boolean("skip_existing", false)?;
    let makes = makes(config)?;
    if model.trim().is_empty() {
        return Err(config.failure("model_id is null or empty, cannot process it"));
    }
    let named = unflatten::map(map).ok().filter(is_named);
    let map = named.ok_or_else(|| {
        config.failure("Unable to create the processor as field_map has invalid key or value")
    })?;
    Ok(Box::new(Embedding {
        makes,
        model,
        fields: fields(&map),
        batch,
        skip_existing,
    }))
}

/// Whether each field in `map`, of which there is at least one, has a field for its vectors.
fn is_named(map: &Map<String, Value>) -> bool {
    let is_named = |value: &Value| match value {
        Value::Object(map) => is_named(map),
        Value::Null => false,
        other => java::to_string(other)
            .split('.')
            .all(|part| !part.trim().is_empty()),
    };
    !map.is_empty() && map.values().all(is_named)
}

impl Step for Embedding {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        if unflatten::has_dots(doc.ctx()) {
            *doc.ctx_mut() = unflatten::map(doc.ctx().clone())?;
        }
        check(doc.ctx(), &self.fields)?;
        let mut wanted = Vec::new();
        texts(doc.ctx(), &self.fields, &mut wanted);
        if wanted.is_empty() {
            return Ok(Flow::Continue);
        }
        let existing = self.existing(doc.ctx(), env);
        let missing: Vec<&str> = wanted
            .iter()
            .copied()
            .filter(|text| !existing.contains_key(*text))
            .collect();
        let mut made = if missing.is_empty() {
            Vec::new()
        } else {
            let models = env.models.as_deref_mut().ok_or_else(|| {
                IndexError::of(
                    ErrorKind::IllegalStateException,
                    "no model can be asked here",
                )
            })?;
            match models.answers(&self.model, self.makes.wish(), &missing, self.batch)? {
                Some(answers) => answers
                    .into_iter()
                    .map(|answer| self.makes.kept(answer))
                    .collect::<Result<_, _>>()?,
                // This run is thrown away.
                None => return Ok(Flow::Continue),
            }
        }
        .into_iter();
        let vectors: Vec<Value> = wanted
            .iter()
            .filter_map(|text| existing.get(*text).cloned().or_else(|| made.next()))
            .collect();
        let in_list = self.makes.in_list();
        put(
            doc.ctx_mut(),
            &self.fields,
            in_list,
            &mut vectors.into_iter(),
        )?;
        Ok(Flow::Continue)
    }
}

impl Embedding {
    /// The vectors that the stored document with the id of `ctx` has, by their text, when they are used again.
    fn existing(&self, ctx: &Map<String, Value>, env: &Env<'_>) -> HashMap<String, Value> {
        let text = |name: &str| ctx.get(name).and_then(Value::as_str);
        let mut found = HashMap::new();
        let stored = env.target.filter(|_| self.skip_existing);
        if let (Some(target), Some(index), Some(id)) = (stored, text("_index"), text("_id"))
            && let Some(stored) = target.stored(index, id, text("_routing"))
            && let Ok(stored) = unflatten::map(stored)
        {
            pairs(&stored, &self.fields, self.makes, &mut found);
        }
        found
    }
}

/// Whether a model gets `text`.
fn has_words(text: &str) -> bool {
    !text.trim().is_empty()
}

/// Adds to `found` the texts of `map` that `fields` name, in the order in which [`put`] takes their vectors.
fn texts<'a>(map: &'a Map<String, Value>, fields: &Fields, found: &mut Vec<&'a str>) {
    for (name, node) in fields {
        match (node, map.get(name)) {
            (Node::Within(fields), Some(Value::Object(map))) => texts(map, fields, found),
            (Node::Within(fields), Some(Value::Array(items))) => {
                for map in items.iter().filter_map(Value::as_object) {
                    texts(map, fields, found);
                }
            }
            (Node::Into(_), Some(Value::String(text))) if has_words(text) => found.push(text),
            (Node::Into(_), Some(Value::Array(items))) => {
                found.extend(items.iter().filter_map(Value::as_str));
            }
            _ => {}
        }
    }
}

/// Puts `vectors`, those of [`texts`], into `map`.
fn put(
    map: &mut Map<String, Value>,
    fields: &Fields,
    in_list: &str,
    vectors: &mut impl Iterator<Item = Value>,
) -> Result<(), IndexError> {
    // A field with vectors may have the name of one with texts, so they go in once all texts are read.
    let mut made = Vec::new();
    for (name, node) in fields {
        match (node, map.get_mut(name)) {
            (Node::Within(fields), Some(Value::Object(map))) => put(map, fields, in_list, vectors)?,
            (Node::Within(fields), Some(Value::Array(items))) => {
                for map in items.iter_mut().filter_map(Value::as_object_mut) {
                    put(map, fields, in_list, vectors)?;
                }
            }
            (Node::Into(target), Some(Value::String(text))) if has_words(text) => {
                made.extend(vectors.next().map(|vector| (target, vector)));
            }
            (Node::Into(target), Some(Value::Array(items))) => {
                let list = vectors.by_ref().take(items.len());
                let list = list.map(|vector| json!({in_list: vector})).collect();
                made.push((target, Value::Array(list)));
            }
            _ => {}
        }
    }
    for (target, value) in made {
        unflatten::put(map, target, value)?;
    }
    Ok(())
}

/// Adds to `found` the vectors that `map` already has, by the text that each was made of.
fn pairs(
    map: &Map<String, Value>,
    fields: &Fields,
    makes: Makes,
    found: &mut HashMap<String, Value>,
) {
    for (name, node) in fields {
        match (node, map.get(name)) {
            (Node::Within(fields), Some(Value::Object(map))) => pairs(map, fields, makes, found),
            (Node::Within(fields), Some(Value::Array(items))) => {
                for map in items.iter().filter_map(Value::as_object) {
                    pairs(map, fields, makes, found);
                }
            }
            (Node::Into(target), Some(value)) => {
                let mut parts = target.split('.');
                let first = parts.next().and_then(|part| map.get(part));
                let vectors = parts
                    .try_fold(first, |at, part| Some(at?.get(part)))
                    .flatten();
                match (value, vectors) {
                    (Value::String(text), Some(vector)) if makes.is(vector) => {
                        found.insert(text.clone(), vector.clone());
                    }
                    (Value::Array(texts), Some(Value::Array(vectors)))
                        if texts.len() == vectors.len() =>
                    {
                        let texts = texts.iter().filter_map(Value::as_str);
                        let vectors = vectors
                            .iter()
                            .filter_map(|vector| vector.get(makes.in_list()));
                        found.extend(texts.map(str::to_owned).zip(vectors.cloned()));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
