//! `text_chunking`: cuts long texts into parts, each short enough for a model.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/text-chunking/>

use serde_json::{Map, Value};

use super::{
    Env, Flow, Step,
    chunker::{Chunker, Limit},
    texts::{Fields, Node, check, fields},
};
use crate::{
    analysis::run::MAX_TOKENS,
    error::IndexError,
    ingest::{config::Config, document::Document},
};

#[derive(Debug)]
struct TextChunking {
    fields: Fields,
    chunker: Chunker,
    ignore_missing: bool,
}

/// Parses `text_chunking`: `field_map`, `algorithm`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and its error for an algorithm or a parameter it refuses.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let fields = fields(&config.map("field_map")?);
    let algorithm = config.map("algorithm")?;
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let chunker = Chunker::parse(&algorithm).map_err(|reason| config.failure(&reason))?;
    Ok(Box::new(TextChunking {
        fields,
        chunker,
        ignore_missing,
    }))
}

impl Step for TextChunking {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        check(doc.ctx(), &self.fields)?;
        let index = doc.ctx().get("_index").and_then(Value::as_str);
        let tokens = env.target.zip(index);
        let tokens = tokens.map_or(MAX_TOKENS, |(target, index)| target.max_tokens(index));
        let mut limit = self.chunker.limit(count(doc.ctx(), &self.fields), tokens);
        self.cut(doc.ctx_mut(), &self.fields, &mut limit)?;
        Ok(Flow::Continue)
    }
}

impl TextChunking {
    /// Cuts the texts of `map` that `fields` name.
    fn cut(
        &self,
        map: &mut Map<String, Value>,
        fields: &Fields,
        limit: &mut Limit,
    ) -> Result<(), IndexError> {
        for (name, node) in fields {
            let target = match (node, map.get_mut(name)) {
                (Node::Within(fields), Some(Value::Object(map))) => {
                    self.cut(map, fields, limit)?;
                    continue;
                }
                (Node::Within(fields), Some(Value::Array(items))) => {
                    for map in items.iter_mut().filter_map(Value::as_object_mut) {
                        self.cut(map, fields, limit)?;
                    }
                    continue;
                }
                (Node::Within(_), _) => continue,
                (Node::Into(target), _) => target,
            };
            let mut parts = Vec::new();
            match map.get(name) {
                None | Some(Value::Null) if self.ignore_missing => continue,
                Some(Value::String(text)) if text.trim().is_empty() => {}
                Some(Value::String(text)) => self.chunker.cut(text, limit, &mut parts)?,
                Some(Value::Array(items)) => {
                    for text in items.iter().filter_map(Value::as_str) {
                        self.chunker.cut(text, limit, &mut parts)?;
                    }
                }
                _ => {}
            }
            let parts = parts.into_iter().map(Value::from).collect();
            map.insert(target.clone(), Value::Array(parts));
        }
        Ok(())
    }
}

/// How many texts of `map` are to be cut.
fn count(map: &Map<String, Value>, fields: &Fields) -> usize {
    let is_text = |value: &&Value| value.as_str().is_some_and(|text| !text.is_empty());
    let counted = fields
        .iter()
        .map(|(name, node)| match (node, map.get(name)) {
            (Node::Within(fields), Some(Value::Object(map))) => count(map, fields),
            (Node::Within(fields), Some(Value::Array(items))) => {
                let maps = items.iter().filter_map(Value::as_object);
                maps.map(|map| count(map, fields)).sum()
            }
            (Node::Into(_), Some(Value::Array(items))) => items.iter().filter(is_text).count(),
            (Node::Into(_), value) => usize::from(value.as_ref().is_some_and(is_text)),
            _ => 0,
        });
    counted.sum()
}

#[cfg(test)]
mod tests;
