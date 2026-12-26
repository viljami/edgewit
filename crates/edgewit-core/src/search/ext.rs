//! `ext` in the body of a search: what plugins want to know. The processors `rerank` and
//! `ml_inference` read theirs there (ADR 0343, ADR 0345).

use super::request::unknown_key;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::Field,
};

/// The parts that there are.
const KNOWN: [&str; 2] = ["ml_inference", "rerank"];

/// Refuses a part for a plugin that Edgewit has nothing of.
pub(super) fn check(field: &Field) -> Result<(), IndexError> {
    let parts = field.value.fields().ok_or_else(|| unknown_key(field))?;
    match parts
        .iter()
        .find(|part| !KNOWN.contains(&part.name.as_str()))
    {
        None => Ok(()),
        Some(part) => Err(IndexError::of(
            ErrorKind::NamedObjectNotFoundException,
            format!(
                "[{}:{}] unknown field [{}]",
                part.value.pos.line, part.value.pos.col, part.name
            ),
        )),
    }
}

#[cfg(test)]
mod tests;
