//! `text_embedding`: puts beside the texts of a document the vectors that a model makes of them, to search by meaning. A
//! text gets a vector, and a list of texts a list of `{"knn": vector}`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/text-embedding/>

use std::{borrow::Cow, collections::HashMap};

use edgewit_neural_stats::usage::SEISMIC_ENCODING;
use serde_json::{Map, Value, json};

use super::{
    Env, Flow, Step,
    texts::{Fields, Node, check, fields},
};
use crate::{
    error::IndexError,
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

    pub const fn wish(self) -> Wish {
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
    ///
    /// # Errors
    ///
    /// A word weighs less than nothing.
    pub fn kept(self, answer: Value) -> Result<Value, IndexError> {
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
        let mut made = Vec::new();
        for (wish, fields) in self.parts(doc.ctx(), env) {
            made.push((
                wish.clone(),
                self.made((wish, &fields), doc.ctx(), &existing, env)?,
                fields,
            ));
        }
        // When a model has to be asked first, this run is thrown away.
        for (wish, vectors, fields) in made {
            let Some(vectors) = vectors else { continue };
            if wish == Wish::Tokens
                && let Some(used) = &mut env.used
            {
                used.push(SEISMIC_ENCODING);
            }
            let in_list = self.makes.in_list();
            put(doc.ctx_mut(), &fields, in_list, &mut vectors.into_iter())?;
        }
        Ok(Flow::Continue)
    }
}

impl Embedding {
    /// The fields of `ctx` by what the model is asked for them, without those that ask nothing.
    fn parts(&self, ctx: &Map<String, Value>, env: &Env<'_>) -> Vec<(Wish, Cow<'_, Fields>)> {
        let index = ctx.get("_index").and_then(Value::as_str);
        let numbers = match (self.makes, env.target, index) {
            (Makes::Words(_), Some(target), Some(index)) => target.by_number(index),
            _ => Vec::new(),
        };
        if numbers.is_empty() {
            return vec![(self.makes.wish(), Cow::Borrowed(&self.fields))];
        }
        let in_list = self.makes.in_list();
        let is_number = |path: &str| {
            let listed = format!("{path}.{in_list}");
            numbers
                .iter()
                .any(|number| number == path || *number == listed)
        };
        let parts = [(Wish::Tokens, true), (Wish::Words, false)];
        let parts = parts.map(|(wish, is_by_number)| {
            let fields = part(&self.fields, "", &|path| is_number(path) == is_by_number);
            (wish, Cow::Owned(fields))
        });
        let has_texts = |fields: &Fields| {
            let mut found = Vec::new();
            texts(ctx, fields, &mut found);
            !found.is_empty()
        };
        parts
            .into_iter()
            .filter(|(_, fields)| has_texts(fields))
            .collect()
    }

    /// What the model makes of each text of `fields` in `ctx`; `None` when it has to be asked first.
    fn made(
        &self,
        (wish, fields): (Wish, &Fields),
        ctx: &Map<String, Value>,
        existing: &HashMap<String, Value>,
        env: &mut Env<'_>,
    ) -> Result<Option<Vec<Value>>, IndexError> {
        let mut wanted = Vec::new();
        texts(ctx, fields, &mut wanted);
        let missing: Vec<&str> = wanted
            .iter()
            .copied()
            .filter(|text| !existing.contains_key(*text))
            .collect();
        let mut answers = Vec::new().into_iter();
        if !missing.is_empty() {
            let models = env.models()?;
            let Some(said) = models.answers(&self.model, wish, &missing, self.batch)? else {
                return Ok(None);
            };
            answers = said.into_iter();
        }
        let vectors = wanted.iter().filter_map(|text| {
            let known = existing.get(*text).cloned().map(Ok);
            known.or_else(|| answers.next().map(|answer| self.makes.kept(answer)))
        });
        vectors.collect::<Result<_, _>>().map(Some)
    }

    /// The vectors that the stored document with the id of `ctx` has, by their text, when they are used again.
    fn existing(&self, ctx: &Map<String, Value>, env: &Env<'_>) -> HashMap<String, Value> {
        let mut found = HashMap::new();
        if self.skip_existing
            && let Some(stored) = stored(ctx, env)
            && let Ok(stored) = unflatten::map(stored)
        {
            pairs(&stored, &self.fields, self.makes, &mut found);
        }
        found
    }
}

/// The fields in `fields`, which are in the object at `path`, whose results go where `is_in` says.
fn part(fields: &Fields, path: &str, is_in: &impl Fn(&str) -> bool) -> Fields {
    let at = |name: &str| {
        if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}.{name}")
        }
    };
    let parts = fields.iter().filter_map(|(name, node)| {
        let node = match node {
            Node::Into(target) => is_in(&at(target)).then(|| node.clone())?,
            Node::Within(fields) => Node::Within(part(fields, &at(name), is_in)),
        };
        Some((name.clone(), node))
    });
    parts.collect()
}

/// The document with the id of `ctx` as it is stored.
pub(super) fn stored(ctx: &Map<String, Value>, env: &Env<'_>) -> Option<Map<String, Value>> {
    let text = |name: &str| ctx.get(name).and_then(Value::as_str);
    let (index, id) = (text("_index")?, text("_id")?);
    env.target?.stored(index, id, text("_routing"))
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
