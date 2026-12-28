//! What `json_set`, `json_append`, `json_extend` and `json_delete` change in a document.

use super::{
    doc::Doc,
    path::{Path, Step},
};
use crate::sql::expression::value::Val;

/// Puts `new`, which is `value` of the row, at every place `path` leads to. A name an object does not have, or has with
/// `null`, is added with the value as text, as OpenSearch does it, and a place that a list does not have at its end.
pub fn set(doc: &mut Doc, path: &Path, new: &Doc, value: &Val) {
    if !path.0.is_empty() {
        put(doc, &path.0, new, value);
    }
}

fn put(doc: &mut Doc, steps: &[Step], new: &Doc, value: &Val) {
    let Some((step, rest)) = steps.split_first() else {
        *doc = new.clone();
        return;
    };
    match (step, doc) {
        (Step::Name(name), Doc::Map(fields)) => {
            match fields.iter_mut().find(|(known, _)| known == name) {
                Some((_, Doc::Null)) | None
                    if !matches!(rest.first(), None | Some(Step::Name(_))) => {}
                Some((_, Doc::Null)) | None => {
                    fields.retain(|(known, _)| known != name);
                    fields.push((name.clone(), Doc::Text(value.java_text())));
                }
                Some((_, known)) => put(known, rest, new, value),
            }
        }
        (Step::Name(_) | Step::At(0..), Doc::List(items))
            if rest.is_empty() && step.places(items.len()).is_empty() =>
        {
            items.push(new.clone());
        }
        // `{}` is every value of a list, and nothing of an object.
        (Step::All, Doc::Map(_)) => {}
        (step, doc) => step.each(doc, &mut |child| put(child, rest, new, value)),
    }
}

/// Adds `values` to the end of each list that `path` leads to, where `{}` is every value of a list and nothing of an
/// object.
pub fn append(doc: &mut Doc, path: &Path, values: &[Doc]) {
    add(doc, &path.0, values);
}

fn add(doc: &mut Doc, steps: &[Step], values: &[Doc]) {
    match (steps.split_first(), doc) {
        (None, Doc::List(items)) => items.extend_from_slice(values),
        (None, _) | (Some((Step::All, _)), Doc::Map(_)) => {}
        (Some((step, rest)), doc) => step.each(doc, &mut |child| add(child, rest, values)),
    }
}

/// `doc` without what `path` leads to; a field that is `null` stays.
pub fn without(mut doc: Doc, path: &Path) -> Doc {
    if let Some((last, before)) = path.0.split_last() {
        each(&mut doc, before, &mut |found| match (found, last) {
            (Doc::Map(fields), Step::Name(name)) => {
                fields.retain(|(known, value)| known != name || *value == Doc::Null);
            }
            (Doc::Map(fields), Step::All) => fields.clear(),
            (Doc::List(items), step) => {
                let places = step.places(items.len());
                let mut at = 0;
                items.retain(|_| {
                    at += 1;
                    !places.contains(&(at - 1))
                });
            }
            _ => {}
        });
    }
    doc
}

/// Calls `act` with every value that `steps` lead to.
fn each(doc: &mut Doc, steps: &[Step], act: &mut dyn FnMut(&mut Doc)) {
    match steps.split_first() {
        None => act(doc),
        Some((Step::Below, rest)) => {
            each(doc, rest, act);
            Step::All.each(doc, &mut |child| each(child, steps, act));
        }
        Some((step, rest)) => step.each(doc, &mut |child| each(child, rest, act)),
    }
}

impl Step {
    /// Calls `act` with every value right in `doc` that the step leads to.
    fn each(&self, doc: &mut Doc, act: &mut dyn FnMut(&mut Doc)) {
        match doc {
            Doc::List(items) => {
                for at in self.places(items.len()) {
                    if let Some(item) = items.get_mut(at) {
                        act(item);
                    }
                }
            }
            Doc::Map(fields) => {
                for (name, value) in fields {
                    if *self == Self::All || matches!(self, Self::Name(own) if own == name) {
                        act(value);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
