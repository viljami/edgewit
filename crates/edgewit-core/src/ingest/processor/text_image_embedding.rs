//! `text_image_embedding` (ADR 0512): puts the vector that a model makes of a text and an image together into one field of
//! the document. The image is a text in Base64, and either of the two can be missing.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/text-image-embedding/>

use serde_json::{Map, Value, json};

use super::{Env, Flow, Step, text_embedding::stored};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, java, models::Wish},
};

const TEXT: &str = "text";
const IMAGE: &str = "image";

#[derive(Debug)]
struct Embedding {
    model: String,
    /// Where the vector goes.
    target: String,
    text: Option<String>,
    image: Option<String>,
    skip_existing: bool,
}

/// Parses `text_image_embedding`: `model_id`, `embedding`, `field_map`, `skip_existing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and its error for a model without a name or other fields than a
/// text and an image.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let model = config.string("model_id")?;
    let target = config.string("embedding")?;
    let map = config.map("field_map")?;
    let skip_existing = config.boolean("skip_existing", false)?;
    if model.trim().is_empty() {
        return Err(config.failure("model_id is null or empty, can not process it"));
    }
    let is_wrong = |(name, field): (&String, &Value)| name.trim().is_empty() || field.is_null();
    if map.is_empty() || map.iter().any(is_wrong) {
        return Err(config.failure(
            "Unable to create the TextImageEmbedding processor as field_map has invalid key or value",
        ));
    }
    if map.keys().any(|name| name != TEXT && name != IMAGE) {
        return Err(config.failure(
            "Unable to create the TextImageEmbedding processor with provided field name(s). Following names are supported \
             [text,image]",
        ));
    }
    let field = |name: &str| map.get(name).map(java::to_string);
    Ok(Box::new(Embedding {
        model,
        target,
        text: field(TEXT),
        image: field(IMAGE),
        skip_existing,
    }))
}

impl Step for Embedding {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let text = given(doc.ctx(), self.text.as_ref())?;
        let image = given(doc.ctx(), self.image.as_ref())?;
        if text.is_none() && image.is_none() {
            return Ok(Flow::Continue);
        }
        if let Some(vector) = self.existing(doc.ctx(), env) {
            doc.set(&self.target, vector)?;
            return Ok(Flow::Continue);
        }
        // One input of two parts: an image without a text comes behind `null`.
        let mut docs = vec![json!(text)];
        docs.extend(image.map(Value::from));
        let body = json!({
            "text_docs": docs,
            "return_number": true,
            "target_response": ["sentence_embedding"],
            "parameters": {"content_type": "passage"},
        });
        let wish = Wish::Answer("text_embedding".to_owned());
        let models = env.models()?;
        let answers = models.answers(&self.model, wish, &[&body.to_string()], 1)?;
        // Without an answer yet, this run is thrown away.
        if let Some(answer) = answers.and_then(|answers| answers.into_iter().next()) {
            doc.set(&self.target, vector(&answer)?)?;
        }
        Ok(Flow::Continue)
    }
}

impl Embedding {
    /// The vector of the stored document with the id of `ctx`, when it is used again: what it is made of did not change.
    fn existing(&self, ctx: &Map<String, Value>, env: &Env<'_>) -> Option<Value> {
        if !self.skip_existing {
            return None;
        }
        let stored = stored(ctx, env)?;
        let fields = [&self.text, &self.image].into_iter().flatten();
        let mut given = fields.filter(|field| ctx.contains_key(*field));
        let is_same = given.all(|field| stored.get(field) == ctx.get(field));
        let (first, rest) = self.target.split_once('.').unwrap_or((&self.target, ""));
        let mut names = rest.split('.').filter(|name| !name.is_empty());
        let vector = names.try_fold(stored.get(first)?, |value, name| value.get(name));
        let vector = vector.filter(|_| is_same)?;
        (!vector.is_null()).then(|| vector.clone())
    }
}

/// The text in `field`, if the document has it.
fn given<'a>(
    ctx: &'a Map<String, Value>,
    field: Option<&String>,
) -> Result<Option<&'a str>, IndexError> {
    let Some((field, value)) = field.and_then(|field| Some((field, ctx.get(field)?))) else {
        return Ok(None);
    };
    let is = match value {
        Value::String(text) if !text.trim().is_empty() => return Ok(Some(text)),
        Value::Null => "Currently it is null".to_owned(),
        _ => format!(
            "Currently it is '{}'. Type is class {}",
            java::to_string(value),
            java::type_name(value)
        ),
    };
    Err(IndexError::illegal_argument(format!(
        "Unsupported format of the field in the document, {field} value must be a non-empty string. {is}"
    )))
}

/// The vector in `answer`, that of `_predict`.
fn vector(answer: &Value) -> Result<Value, IndexError> {
    let vector = answer.pointer("/inference_results/0/output/0/data");
    vector
        .filter(|vector| vector.is_array())
        .cloned()
        .ok_or_else(|| {
            IndexError::of(
                ErrorKind::IllegalStateException,
                "the model's answer has no vector: its connector needs a post_process_function that finds it",
            )
        })
}

#[cfg(test)]
mod tests;
