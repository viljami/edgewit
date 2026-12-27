//! `ext` in the body of a search: what plugins want to know. The processors `rerank` and
//! `ml_inference` read theirs there (ADR 0343, ADR 0345), `ltr_log` asks for the scores of features (ADR 0347), `ubi`
//! says who searches for what (ADR 0348), and `generative_qa_parameters` what a model is asked about the hits (ADR 0350).

use super::{
    generative,
    ltr::logging::{self, Log},
    request::unknown_key,
    ubi::{self, Ubi},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::Field,
};

/// The parts that there are.
const KNOWN: [&str; 5] = [
    "ml_inference",
    "rerank",
    logging::NAME,
    ubi::NAME,
    generative::NAME,
];

/// The parts that the search itself needs.
type Parts = (Vec<Log>, Option<Box<Ubi>>);

/// The logs that `field` asks for, and what it says about the user. Refuses a part for a plugin that Edgewit has nothing of.
pub(super) fn parse(field: &Field) -> Result<Parts, IndexError> {
    let parts = field.value.fields().ok_or_else(|| unknown_key(field))?;
    match parts
        .iter()
        .find(|part| !KNOWN.contains(&part.name.as_str()))
    {
        None => {
            let part = |name: &str| parts.iter().rfind(|part| part.name == name);
            let logs = part(logging::NAME).map(|logs| logging::parse(&logs.value));
            let ubi = part(ubi::NAME).map(ubi::parse);
            // A pipeline reads it again, when there is one.
            if let Some(asked) = part(generative::NAME) {
                generative::parse(&asked.value)?;
            }
            Ok((
                logs.transpose()?.unwrap_or_default(),
                ubi.transpose()?.map(Box::new),
            ))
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
