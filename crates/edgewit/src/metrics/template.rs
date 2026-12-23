//! The index template of a data stream of metrics, after Data Prepper's `metrics-otel-v1-index-template`.

use serde_json::{Value, json};

/// The name of the template that Edgewit makes for `target`.
pub fn name(target: &str) -> String {
    format!("edgewit-metrics-{target}")
}

/// A template for `target` alone, below every other that will ever match it.
///
/// Attributes are the clients' own, so one that does not fit the first of its name is left out of the document's
/// fields instead of refusing the document.
///
/// # Errors
///
/// None: the template is part of this crate.
pub fn body(target: &str) -> serde_json::Result<Value> {
    let mut template: Value = serde_json::from_str(include_str!("template.json"))?;
    template["index_patterns"] = json!([target]);
    Ok(template)
}
