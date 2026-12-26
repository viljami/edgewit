//! `ext` in the body of a search: what plugins want to know. The processors `rerank` and
//! `ml_inference` read theirs there (ADR 0343, ADR 0345), and `ltr_log` asks for the scores of features (ADR 0347).

use super::{
    ltr::logging::{self, Log},
    request::unknown_key,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::Field,
};

/// The parts that there are.
const KNOWN: [&str; 3] = ["ml_inference", "rerank", logging::NAME];

/// The logs that `field` asks for. Refuses a part for a plugin that Edgewit has nothing of.
pub(super) fn logs(field: &Field) -> Result<Vec<Log>, IndexError> {
    let parts = field.value.fields().ok_or_else(|| unknown_key(field))?;
    match parts
        .iter()
        .find(|part| !KNOWN.contains(&part.name.as_str()))
    {
        None => {
            let logs = parts.iter().rfind(|part| part.name == logging::NAME);
            logs.map_or_else(|| Ok(Vec::new()), |logs| logging::parse(&logs.value))
        }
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
