//! Calls of `_predict` for models that say how well texts answer a question.

use serde_json::Value;

use crate::{
    Refusal,
    fields::{list, object, text, written},
    tensor::{Output, Tensor},
};

/// The name that OpenSearch gives the numbers of a text.
const NAME: &str = "similarity";

/// A call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub query: String,
    pub texts: Vec<String>,
}

impl Call {
    /// The call that `body` describes.
    ///
    /// # Errors
    ///
    /// It has no texts or no query.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "predict")?;
        let texts = list(fields, "text_docs")?.unwrap_or_default();
        if texts.is_empty() {
            return Err(Refusal::bad("No text documents were provided"));
        }
        let query = text(fields, "query_text")?;
        Ok(Self {
            query: query.ok_or_else(|| Refusal::bad("No query text was provided"))?,
            texts: texts.iter().map(written).collect(),
        })
    }
}

/// The part of the answer for one text with `scores`.
#[must_use]
pub fn output(scores: &[f32]) -> Output {
    Output {
        tensors: vec![Tensor::floats(NAME, scores)],
        status: None,
    }
}

#[cfg(test)]
mod tests;
