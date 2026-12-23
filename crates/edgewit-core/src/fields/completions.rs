//! The texts to complete in a document, and their contexts, which may be values of other fields (ADR 0166).

use serde_json::{Map, Value};

use super::{
    Indexed, is_ignored, lookup,
    walk::{Found, Reads},
};
use crate::{
    completion::{self, contexts::Contexts},
    error::IndexError,
    mapping::{CompletionField, FieldType, Mappings, Properties},
};

impl Found<'_> {
    /// Adds the texts to complete in a context.
    pub(super) fn complete(&mut self, mappings: &Mappings) {
        for (path, value) in std::mem::take(&mut self.waiting) {
            if let Some(FieldType::Completion(field)) = lookup(mappings, &path) {
                let contexts = self.contexts(mappings, field).unwrap_or_default();
                self.complete_with(field, &path, &value, &contexts);
            }
        }
    }

    fn contexts(
        &self,
        mappings: &Mappings,
        field: &CompletionField,
    ) -> Result<Contexts, IndexError> {
        let kept = |(path, value): &&(String, Indexed)| !is_ignored(mappings, path, value);
        let kept = self.values.iter().filter(kept);
        completion::contexts::of_document(mappings, field, kept)
    }

    pub(super) fn complete_with(
        &mut self,
        field: &CompletionField,
        path: &str,
        value: &Value,
        contexts: &Contexts,
    ) {
        let (terms, blank) = completion::terms(field, value, contexts);
        let terms = terms.into_iter().map(Indexed::Keyword);
        let terms = terms.map(|term| (path.to_owned(), term));
        self.values.extend(terms);
        self.blank.extend(blank.then(|| path.to_owned()));
    }
}

/// Checks the contexts of the texts to complete in `document`.
///
/// # Errors
///
/// Those of [`completion::check_contexts`] and [`completion::contexts::of_document`].
pub fn check_contexts(
    mappings: &Mappings,
    document: &Map<String, Value>,
) -> Result<(), IndexError> {
    if !completes(&mappings.properties) {
        return Ok(());
    }
    let mut found = Found::of(mappings, document, Reads::Index);
    for (path, value) in std::mem::take(&mut found.waiting) {
        if let Some(FieldType::Completion(field)) = lookup(mappings, &path) {
            let contexts = found.contexts(mappings, field)?;
            completion::check_contexts(field, &path, &value, &contexts)?;
        }
    }
    Ok(())
}

/// The terms of the `completion` field at `path` in the document `source`.
#[must_use]
pub fn completions(mappings: &Mappings, source: &str, path: &str) -> Vec<String> {
    let values = Found::read(mappings, source, Reads::Index)
        .values
        .into_iter();
    let terms = values.filter_map(|(of, value)| match value {
        Indexed::Keyword(term) if of == path => Some(term),
        _ => None,
    });
    terms.collect()
}

/// Whether one of `properties`, at any depth, is a `completion` field.
pub(super) fn completes(properties: &Properties) -> bool {
    properties.values().any(|field| match field {
        FieldType::Completion(_) => true,
        FieldType::Object(inner) => completes(inner),
        FieldType::Text(text) => completes(&text.fields),
        _ => false,
    })
}
