//! What a language model answered.

use serde_json::{Map, Value};

/// The JSON object in `text`, which can have words around it.
#[must_use]
pub fn object(text: &str) -> Option<Map<String, Value>> {
    let text = text.trim();
    let inside = || {
        if let Some((_, rest)) = text.split_once("```json") {
            return rest.rsplit_once("```").map_or(rest, |(inside, _)| inside);
        }
        let between = text.find('{').zip(text.rfind('}'));
        between
            .and_then(|(start, end)| text.get(start..=end))
            .unwrap_or(text)
    };
    let object = |text: &str| serde_json::from_str(text.trim()).ok();
    object(text).or_else(|| object(inside()))
}

#[cfg(test)]
mod tests;
