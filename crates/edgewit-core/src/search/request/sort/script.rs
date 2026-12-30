//! `_script` in `sort`: a script gives the values that the hits sort by (ADR 0488).
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/sort/ScriptSortBuilder.java>

use super::{
    SortMode, SortSpec, descending, mode,
    nested::{self, Given},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    object_shape::{Read, Shape, at},
    painless::{self, Definition},
};

/// The script of an entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SortScript {
    pub definition: Definition,
    /// Whether it gives texts, and no numbers.
    pub is_text: bool,
}

const SHAPE: Shape = Shape {
    name: "_script",
    required: &["script", "type"],
    optional: &["order", "mode", "nested_path", "nested_filter", "nested"],
};

/// The parameters read so far.
#[derive(Default)]
struct Parts {
    script: Option<Definition>,
    is_text: Option<bool>,
    descending: bool,
    mode: Option<SortMode>,
    given: Given,
    /// What came before the script and its type: read when both are there, as OpenSearch does.
    waiting: Vec<Field>,
}

/// Reads `{"_script": {"type": "number", "script": "doc['price'].value * params.rate", …}}`.
///
/// # Errors
///
/// OpenSearch's for a parameter that is missing or unknown, or that has a value it cannot be.
pub(super) fn parse(field: &Field) -> Result<SortSpec, IndexError> {
    let read = SHAPE.read(&field.value, part, |_| Ok(()));
    let (parts, ()) = read.map_err(|why| *why.error)?;
    let mut spec = SortSpec::new(&field.name, parts.descending);
    spec.mode = parts.mode;
    spec.among = parts.given.among();
    let script = parts.script.zip(parts.is_text);
    spec.script = script.map(|(definition, is_text)| {
        Box::new(SortScript {
            definition,
            is_text,
        })
    });
    Ok(spec)
}

fn part(parts: &mut Parts, param: &Field) -> Read<()> {
    let is_built = |parts: &Parts| parts.script.is_some() && parts.is_text.is_some();
    let is_optional = SHAPE.optional.contains(&param.name.as_str());
    if is_optional && !is_built(parts) {
        parts.waiting.push(param.clone());
        return Ok(());
    }
    taken(parts, param)?;
    if !is_built(parts) {
        return Ok(());
    }
    for before in std::mem::take(&mut parts.waiting) {
        taken(parts, &before).map_err(|why| {
            let what = "failed to build [_script] after last required field arrived";
            let what = format!("[{}:{}] {what}", why.at.line, why.at.col);
            let error = IndexError::of(ErrorKind::XContentParseException, what);
            SHAPE.failed(param, at(param.value.pos, error.with_caused_by(*why.error)))
        })?;
    }
    Ok(())
}

fn taken(parts: &mut Parts, param: &Field) -> Read<()> {
    let refused = |why| SHAPE.failed(param, at(param.value.pos, why));
    match (param.name.as_str(), &param.value.kind) {
        ("script", Kind::String(_) | Kind::Object(_)) => {
            let read = painless::read(&param.value);
            parts.script = Some(read.map_err(|why| SHAPE.failed(param, why))?);
        }
        ("type", Kind::String(name)) => parts.is_text = Some(is_text(name).map_err(refused)?),
        ("order", Kind::String(order)) => {
            parts.descending = descending(order).map_err(refused)?;
        }
        ("mode", Kind::String(name)) => {
            let mode = mode(name).map_err(refused)?;
            if parts.is_text == Some(true) && !matches!(mode, SortMode::Min | SortMode::Max) {
                let name = name.to_ascii_lowercase();
                let why = format!("script sort of type [string] doesn't support mode [{name}]");
                return Err(refused(IndexError::illegal_argument(why)));
            }
            parts.mode = Some(mode);
        }
        ("nested" | "nested_filter", Kind::Object(_)) | ("nested_path", Kind::String(_)) => {
            let taken = parts.given.take(param, nested::filter);
            taken.map_err(|refused| {
                let (pos, why) = *refused;
                SHAPE.failed(param, at(pos, why))
            })?;
        }
        (name, _) if SHAPE.required.contains(&name) || SHAPE.optional.contains(&name) => {
            return Err(SHAPE.refused(param));
        }
        _ => return Err(SHAPE.unknown(param)),
    }
    Ok(())
}

fn is_text(name: &str) -> Result<bool, IndexError> {
    match name.to_ascii_lowercase().as_str() {
        "string" => Ok(true),
        "number" => Ok(false),
        _ => Err(IndexError::illegal_argument(format!(
            "Unknown ScriptSortType [{name}]"
        ))),
    }
}

#[cfg(test)]
mod tests;
