//! The `semantic` fields of a document (ADR 0510): after its pipelines, each gets beside it what its model makes of its text.

use edgewit_neural_stats::usage::{SEMANTIC, SEMANTIC_CHUNKS};
use serde_json::{Map, Value, json};

use super::{
    document::Document,
    java,
    models::{Models, Wish},
    processor::{Env, chunker::Chunker, text_embedding::Makes},
    unflatten,
};
use crate::{catalog::IndexMeta, error::IndexError, mapping::semantic::Model, prune::Prune};

/// What cuts a text of a field that says only that it is cut.
const DEFAULT: &str = "fixed_token_length";

/// The `semantic` fields of an index.
#[derive(Debug)]
pub struct Plan {
    fields: Vec<Field>,
    /// How many documents go into one request.
    batch: usize,
}

#[derive(Debug)]
struct Field {
    path: String,
    /// The end of the path of its object, which starts as that of the field does.
    info: String,
    model: String,
    /// None for a text that stays whole.
    chunkers: Option<Vec<Chunker>>,
    prune: Prune,
    skips: bool,
}

/// A text, and where it is in the document: `n.0.f`.
struct Place<'a> {
    field: &'a Field,
    at: String,
    text: String,
}

/// What is made of a text, one or more.
struct Made<'a> {
    place: Place<'a>,
    parts: Vec<String>,
}

impl Plan {
    /// Those of `meta`; `None` for an index that has none.
    #[must_use]
    pub fn of(meta: &IndexMeta) -> Option<Self> {
        let fields = meta.mappings.semantics().map(|semantic| {
            // The parameters were checked when the mapping was read.
            let mut chunkers = semantic.chunkers().unwrap_or_default();
            if chunkers.is_empty() {
                let named = Map::from_iter([(DEFAULT.to_owned(), json!({}))]);
                chunkers.extend(Chunker::parse(&named));
            }
            let path = semantic.path();
            let parent = path.rfind('.').map_or(0, |at| at + 1);
            Field {
                path: path.to_owned(),
                info: semantic.info(path)[parent..].to_owned(),
                model: semantic.model().to_owned(),
                chunkers: semantic.is_chunked().then_some(chunkers),
                prune: semantic.prune().unwrap_or(Prune::NONE),
                skips: semantic.skips(),
            }
        });
        let fields: Vec<Field> = fields.collect();
        let batch = meta.settings.embedded_at_once();
        (!fields.is_empty()).then_some(Self { fields, batch })
    }

    /// Embeds the texts of `doc`. When a model is to be asked first, `env` has the question and the run is thrown away.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is no text, and what goes wrong with a model.
    pub fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<(), IndexError> {
        if unflatten::has_dots(doc.ctx()) {
            *doc.ctx_mut() = unflatten::map(doc.ctx().clone())?;
        }
        let mut places = Vec::new();
        for field in &self.fields {
            let path: Vec<&str> = field.path.split('.').collect();
            let whole = doc.ctx().iter();
            field.find(whole, &path, "", &mut places)?;
        }
        if places.is_empty() {
            return Ok(());
        }
        let models = places.iter().map(|place| place.field.model.as_str());
        let mut models: Vec<&str> = models.collect();
        models.sort_unstable();
        models.dedup();
        let asked = env.models()?;
        let known = models.iter().map(|id| model(asked, id));
        let known: Vec<Option<Model>> = known.collect::<Result<_, _>>()?;
        let Some(known) = known.into_iter().collect::<Option<Vec<Model>>>() else {
            return Ok(());
        };
        let stored = self.stored(doc.ctx(), env);
        let made = cut(places, doc, env)?;
        let mut used = vec![SEMANTIC];
        if made.iter().any(|made| made.place.field.chunkers.is_some()) {
            used.push(SEMANTIC_CHUNKS);
        }
        if let Some(counted) = &mut env.used {
            counted.extend(used);
        }
        for made in made {
            if let Some(info) = stored.as_ref().and_then(|stored| made.reused(stored)) {
                doc.set(&made.place.info(), info)?;
                continue;
            }
            let Some(model) = known
                .iter()
                .find(|model| model.id == made.place.field.model)
            else {
                continue;
            };
            // The model is asked for all the fields before this runs again.
            if let Some(embedded) = made.embedded(model, env.models()?, self.batch)? {
                made.put(model, embedded, doc)?;
            }
        }
        Ok(())
    }

    /// The document that `ctx` replaces, when a field may take its embedding from there.
    fn stored(&self, ctx: &Map<String, Value>, env: &Env<'_>) -> Option<Map<String, Value>> {
        let text = |name: &str| ctx.get(name).and_then(Value::as_str);
        let target = env
            .target
            .filter(|_| self.fields.iter().any(|field| field.skips))?;
        let stored = target.stored(text("_index")?, text("_id")?, text("_routing"))?;
        unflatten::map(stored).ok()
    }
}

/// What is known of the model `id`; `None` while it is asked.
fn model(models: &mut Models, id: &str) -> Result<Option<Model>, IndexError> {
    let facts = models.answers(id, Wish::Facts, &[""], 1)?;
    let facts = facts.and_then(|facts| facts.into_iter().next());
    Ok(facts.map(|facts| Model::read(id, &facts)))
}

/// The parts of the texts at `places`: each whole, or as its field says.
fn cut<'a>(
    places: Vec<Place<'a>>,
    doc: &Document,
    env: &Env<'_>,
) -> Result<Vec<Made<'a>>, IndexError> {
    let index = doc.ctx().get("_index").and_then(Value::as_str);
    let tokens = env
        .target
        .zip(index)
        .map_or(usize::MAX, |(target, index)| target.max_tokens(index));
    let made = places.into_iter().map(|place| {
        let mut parts = vec![place.text.clone()];
        for chunker in place.field.chunkers.iter().flatten() {
            let mut limit = chunker.limit(parts.len(), tokens);
            let mut made = Vec::new();
            for part in &parts {
                chunker.cut(part, &mut limit, &mut made)?;
            }
            parts = made;
        }
        Ok(Made { place, parts })
    });
    made.collect()
}

impl Field {
    /// Adds to `places` the texts at `path` in an object with these `entries`, which is at `parent`.
    fn find<'a>(
        &'a self,
        entries: serde_json::map::Iter<'_>,
        path: &[&str],
        parent: &str,
        places: &mut Vec<Place<'a>>,
    ) -> Result<(), IndexError> {
        let [name, rest @ ..] = path else {
            return Ok(());
        };
        let mut entries = entries;
        match entries.find(|(key, _)| key == name) {
            Some((_, value)) => self.within(value, rest, format!("{parent}{name}"), places),
            None => Ok(()),
        }
    }

    fn within<'a>(
        &'a self,
        value: &Value,
        path: &[&str],
        at: String,
        places: &mut Vec<Place<'a>>,
    ) -> Result<(), IndexError> {
        match value {
            Value::Null => Ok(()),
            Value::String(text) if path.is_empty() => {
                let text = text.clone();
                places.push(Place {
                    field: self,
                    at,
                    text,
                });
                Ok(())
            }
            _ if path.is_empty() => {
                let kind = java::type_name(value);
                Err(IndexError::illegal_argument(format!(
                    "Expect the semantic field at path: {at} to be a string but found: class {kind}."
                )))
            }
            Value::Object(inner) => self.find(inner.iter(), path, &format!("{at}."), places),
            Value::Array(items) => {
                let mut items = items.iter().enumerate();
                items.try_for_each(|(number, item)| {
                    self.within(item, path, format!("{at}.{number}"), places)
                })
            }
            _ => Ok(()),
        }
    }
}

impl Place<'_> {
    /// The path of the object beside the text.
    fn info(&self) -> String {
        let parent = self.at.rfind('.').map_or(0, |at| at + 1);
        format!("{}{}", &self.at[..parent], self.field.info)
    }
}

impl Made<'_> {
    /// The object of the same text in `stored`, the document as it was, when the same model made it.
    fn reused(&self, stored: &Map<String, Value>) -> Option<Value> {
        let field = self.place.field;
        if !field.skips || at(stored, &self.place.at)?.as_str() != Some(&self.place.text) {
            return None;
        }
        let info = at(stored, &self.place.info())?;
        if info["model"]["id"] != field.model {
            return None;
        }
        if field.chunkers.is_some() {
            let chunks = info["chunks"].as_array()?.iter();
            let texts = chunks.filter(|chunk| chunk.is_object());
            let texts: Vec<Option<&str>> = texts.map(|chunk| chunk["text"].as_str()).collect();
            let parts = self.parts.iter().map(|part| Some(part.as_str()));
            if !parts.eq(texts) {
                return None;
            }
        }
        Some(info.clone())
    }

    /// What `model` makes of each part; `None` while it is asked.
    fn embedded(
        &self,
        model: &Model,
        models: &mut Models,
        batch: usize,
    ) -> Result<Option<Vec<Value>>, IndexError> {
        let field = self.place.field;
        let makes = if model.kind()?.ends_with("TEXT_EMBEDDING") {
            Makes::Vector
        } else {
            Makes::Words(field.prune)
        };
        let parts: Vec<&str> = self.parts.iter().map(String::as_str).collect();
        let answers = models.answers(&field.model, makes.wish(), &parts, batch)?;
        let Some(answers) = answers else {
            return Ok(None);
        };
        let kept = answers.into_iter().map(|answer| makes.kept(answer));
        kept.collect::<Result<_, _>>().map(Some)
    }

    /// Puts what `model` made into `doc`.
    fn put(
        self,
        model: &Model,
        embedded: Vec<Value>,
        doc: &mut Document,
    ) -> Result<(), IndexError> {
        let info = self.place.info();
        let mut embedded = embedded.into_iter();
        let about = json!({"id": model.id, "name": model.name, "type": model.kind()?});
        if self.place.field.chunkers.is_some() {
            let parts = self.parts.into_iter().zip(embedded);
            let parts =
                parts.map(|(text, embedding)| json!({"text": text, "embedding": embedding}));
            doc.set(&format!("{info}.chunks"), parts.collect())?;
            return doc.set(&format!("{info}.model"), about);
        }
        doc.set(&format!("{info}.model"), about)?;
        let embedding = embedded.next().unwrap_or_default();
        doc.set(&format!("{info}.embedding"), embedding)
    }
}

/// The value at `path` in `map`, where a number is a place in a list.
fn at<'a>(map: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = map.get(parts.next()?)?;
    parts.try_fold(first, |value, part| match value {
        Value::Array(items) => items.get(part.parse::<usize>().ok()?),
        value => value.get(part),
    })
}

#[cfg(test)]
mod tests;
