//! Calls of `_predict` for models that run inside Edgewit and make vectors: the texts, and which part of the answer is
//! wanted.

use serde_json::{Map, Value};

use crate::{
    Refusal,
    fields::{Fields, flag, list, object, text, unsupported, written},
    tensor::{Output, Tensor},
};

/// The name that OpenSearch gives the vector of a text.
const NAME: &str = "sentence_embedding";

/// Refuses a call that names an `algorithm` which these models do not have. One that names none is for `remote`.
///
/// # Errors
///
/// It is another one.
pub fn check(algorithm: &str) -> Result<(), Refusal> {
    let known = ["text_embedding", "remote"];
    if known
        .iter()
        .any(|name| name.eq_ignore_ascii_case(algorithm))
    {
        return Ok(());
    }
    Err(Refusal::bad(format!(
        "The model runs [text_embedding], not [{algorithm}]"
    )))
}

/// What a text is, for the models that treat questions and documents differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Query,
    Passage,
}

/// A call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub texts: Vec<String>,
    pub kind: Option<Kind>,
    /// Whether the numbers are wanted, and not only their shape.
    has_numbers: bool,
    /// Whether the vector is among what is wanted.
    is_wanted: bool,
}

impl Call {
    /// A call for the vectors of `texts`.
    #[must_use]
    pub const fn new(texts: Vec<String>, kind: Kind) -> Self {
        Self {
            texts,
            kind: Some(kind),
            has_numbers: true,
            is_wanted: true,
        }
    }

    /// The call that `body` describes.
    ///
    /// # Errors
    ///
    /// It has no texts, or asks for something that Edgewit does not have.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "predict")?;
        unsupported(fields, &["return_bytes"])?;
        let texts = list(fields, "text_docs")?.unwrap_or_default();
        if texts.is_empty() {
            return Err(Refusal::bad("Empty text docs"));
        }
        let names = list(fields, "target_response")?.unwrap_or_default();
        let places = list(fields, "target_response_positions")?.unwrap_or_default();
        let has_filter = !names.is_empty() || !places.is_empty();
        Ok(Self {
            texts: texts.iter().map(written).collect(),
            kind: kind(fields)?,
            has_numbers: flag(fields, "return_number")?.unwrap_or(true),
            is_wanted: !has_filter
                || names.iter().any(|name| name == NAME)
                || places.iter().any(|place| *place == 0),
        })
    }

    /// The texts as the model with `config` learned them: some models want a word before a question or a document that
    /// says which it is.
    ///
    /// # Errors
    ///
    /// The model wants one, and the call does not say what its texts are.
    pub fn prefixed(&self, config: Option<&Map<String, Value>>) -> Result<Vec<String>, Refusal> {
        let prefix = |name: &str| config?.get(name)?.as_str();
        let (query, passage) = (prefix("query_prefix"), prefix("passage_prefix"));
        if query.or(passage).is_none() {
            return Ok(self.texts.clone());
        }
        let prefix = match self.kind {
            Some(Kind::Query) => query,
            Some(Kind::Passage) => passage,
            None => {
                return Err(Refusal::bad(
                    "The embedding model chosen is asymmetric. To use it, you must declare whether the input is of \
                     type `QUERY` or of type `PASSAGE`.",
                ));
            }
        };
        let prefix = prefix.unwrap_or_default();
        let texts = self.texts.iter();
        Ok(texts.map(|text| format!("{prefix}{text}")).collect())
    }

    /// The part of the answer for one text with `vector`.
    #[must_use]
    pub fn output(&self, vector: &[f32]) -> Output {
        let mut tensor = Tensor::numbers(
            NAME,
            "FLOAT32",
            vector.iter().copied().map(number).collect(),
        );
        if !self.has_numbers {
            tensor.data = None;
        }
        Output {
            tensors: if self.is_wanted {
                vec![tensor]
            } else {
                Vec::new()
            },
            status: None,
        }
    }
}

/// `number` with as few digits as it takes to tell it from others of its size.
fn number(number: f32) -> Value {
    number
        .to_string()
        .parse::<f64>()
        .map_or(Value::Null, Value::from)
}

fn kind(fields: &Fields) -> Result<Option<Kind>, Refusal> {
    let Some(parameters) = fields.get("parameters").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let parameters = object(parameters, "parameters")?;
    match text(parameters, "content_type")?
        .map(|name| name.to_uppercase())
        .as_deref()
    {
        None => Ok(None),
        Some("QUERY") => Ok(Some(Kind::Query)),
        Some("PASSAGE") => Ok(Some(Kind::Passage)),
        Some(other) => Err(Refusal::bad(format!(
            "[content_type] is [query] or [passage], not [{other}]"
        ))),
    }
}

#[cfg(test)]
mod tests;
