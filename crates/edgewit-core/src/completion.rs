//! The values of a `completion` field (ADR 0166): texts that a search completes, each with a weight. Each text is one term of
//! the index: the words that find it ([`forms`]), its weight and the text itself.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/completion/>

mod forms;

use serde_json::{Map, Value};

pub use forms::{Reads, forms};

use crate::{
    error::{ErrorKind, IndexError},
    json_tree,
    mapping::CompletionField,
};

/// Ends the words of a term.
const END: char = '\0';
/// How many digits a weight has in a term.
const DIGITS: usize = 8;
/// The characters that no text may have, which terms and OpenSearch's own files use.
const RESERVED: [char; 3] = [END, forms::HOLE, forms::BETWEEN];

/// A text to complete.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Input {
    text: String,
    weight: u32,
}

/// What a term says: the words that find a text, its weight, and the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    pub form: &'a str,
    pub weight: u32,
    pub text: &'a str,
}

impl<'a> Entry<'a> {
    /// Reads a term of [`terms`]; `None` for the one of a value without texts.
    #[must_use]
    pub fn read(term: &'a str) -> Option<Self> {
        let (form, rest) = term.split_once(END)?;
        let (weight, text) = rest.split_at_checked(DIGITS)?;
        let weight = u32::from_str_radix(weight, 16).ok()?;
        Some(Self { form, weight, text })
    }
}

/// What a term with the words `form` starts with.
#[must_use]
pub fn start(form: &str) -> String {
    format!("{form}{END}")
}

/// Checks `value`, one of the field at `path`.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for a value that is no text and no object with an `input` and a `weight`, and
/// for a text with a character that it keeps to itself.
pub fn check(field: &CompletionField, path: &str, value: &Value) -> Result<(), IndexError> {
    let inputs = inputs(path, value).map_err(failed)?;
    let mut texts = inputs
        .iter()
        .filter_map(|input| kept(&input.text, field.max_input_length));
    texts.try_for_each(allowed).map_err(failed)
}

/// Checks `text`, a value of the field that a completion field is a multi-field of.
///
/// # Errors
///
/// As [`check`].
pub fn check_text(field: &CompletionField, text: &str) -> Result<(), IndexError> {
    match kept(text, field.max_input_length) {
        Some(text) => allowed(text).map_err(failed),
        None => Ok(()),
    }
}

/// The terms of `value`, and whether one of its texts is blank. A value without texts has the empty term, so that `exists`
/// finds it.
#[must_use]
pub fn terms(field: &CompletionField, value: &Value) -> (Vec<String>, bool) {
    let inputs = match value {
        // Of the field that this is a multi-field of.
        Value::Number(_) | Value::Bool(_) => vec![Input::of(&value.to_string())],
        _ => inputs("", value).unwrap_or_default(),
    };
    let analyzer = field.index_analyzer();
    let mut terms = Vec::new();
    let mut blank = false;
    for input in &inputs {
        let Some(text) = kept(&input.text, field.max_input_length) else {
            blank = true;
            continue;
        };
        let forms = forms(&analyzer, field.reads(), text).into_iter();
        terms.extend(forms.map(|form| format!("{form}{END}{:0DIGITS$x}{text}", input.weight)));
    }
    if terms.is_empty() {
        terms.push(String::new());
    }
    (terms, blank)
}

impl Input {
    fn of(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            weight: 1,
        }
    }
}

fn inputs(path: &str, value: &Value) -> Result<Vec<Input>, IndexError> {
    let mut found = Vec::new();
    match value {
        Value::Null => {}
        Value::Array(items) => {
            for item in items {
                read(path, None, item, &mut found)?;
            }
        }
        _ => {
            let name = path.rsplit('.').next();
            read(path, name, value, &mut found)?;
        }
    }
    Ok(found)
}

/// Reads one text or object of the field at `path`, whose `name` a list does not know.
fn read(
    path: &str,
    name: Option<&str>,
    value: &Value,
    found: &mut Vec<Input>,
) -> Result<(), IndexError> {
    match value {
        Value::String(text) => found.push(Input::of(text)),
        Value::Object(fields) => object(path, fields, found)?,
        _ => {
            return Err(IndexError::of(
                ErrorKind::ParsingException,
                format!(
                    "failed to parse [{}]: expected text or object, but got {}",
                    name.unwrap_or("null"),
                    json_tree::token_of(value)
                ),
            ));
        }
    }
    Ok(())
}

fn object(
    path: &str,
    fields: &Map<String, Value>,
    found: &mut Vec<Input>,
) -> Result<(), IndexError> {
    let refused = |reason: String| Err(IndexError::illegal_argument(reason));
    let (mut texts, mut weight) = (Vec::new(), 1);
    for (name, value) in fields {
        let token = json_tree::token_of(value);
        match (name.as_str(), value) {
            ("input", Value::String(text)) => texts.push(text),
            ("input", Value::Array(items)) => {
                for item in items {
                    let Value::String(text) = item else {
                        let token = json_tree::token_of(item);
                        return refused(format!(
                            "input array must have string values, but was [{token}]"
                        ));
                    };
                    texts.push(text);
                }
            }
            ("input", _) => {
                return refused(format!(
                    "input must be a string or array, but was [{token}]"
                ));
            }
            ("weight", _) => weight = weight_of(value)?,
            ("contexts", _) => {
                return refused(format!(
                    "contexts field is not supported for field: [{path}]"
                ));
            }
            _ => {
                return refused(format!(
                    "unknown field name [{name}], must be one of [input, weight, contexts]"
                ));
            }
        }
    }
    found.extend(texts.into_iter().map(|text| Input {
        text: text.clone(),
        weight,
    }));
    Ok(())
}

fn weight_of(value: &Value) -> Result<u32, IndexError> {
    let (number, shown) = match value {
        Value::String(text) => (text.parse::<i64>().ok(), text.clone()),
        Value::Number(number) => (number.as_i64(), number.to_string()),
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "weight must be a number or string, but was [{}]",
                json_tree::token_of(value)
            )));
        }
    };
    let number = number.ok_or_else(|| {
        IndexError::illegal_argument(format!("weight must be an integer, but was [{shown}]"))
    })?;
    match u32::try_from(number) {
        Ok(weight) if i32::try_from(weight).is_ok() => Ok(weight),
        _ => Err(IndexError::illegal_argument(format!(
            "weight must be in the interval [0..2147483647], but was [{number}]"
        ))),
    }
}

/// `text` as the field keeps it: its first `most` UTF-16 units, and the rest of the last letter; `None` when it is blank.
fn kept(text: &str, most: usize) -> Option<&str> {
    if text.chars().all(|c| c <= ' ') {
        return None;
    }
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        let full = units >= most;
        units += c.len_utf16();
        full
    });
    Some(end.map_or(text, |(end, _)| &text[..end]))
}

fn allowed(text: &str) -> Result<(), IndexError> {
    let mut at = 0;
    for c in text.chars() {
        if RESERVED.contains(&c) {
            return Err(IndexError::illegal_argument(format!(
                "Illegal input [{text}] UTF-16 codepoint [{:#x}] at position {at} is a reserved character",
                u32::from(c)
            )));
        }
        at += c.len_utf16();
    }
    Ok(())
}

fn failed(cause: IndexError) -> IndexError {
    IndexError::mapper_parsing("failed to parse").with_caused_by(cause)
}

#[cfg(test)]
mod tests;
