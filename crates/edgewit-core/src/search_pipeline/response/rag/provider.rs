//! Whose model answers: the name of the model, or the field that the search names, says what its server wants to be asked
//! and where its answer is.

use serde_json::{Map, Value, json};

use super::prompt::{Form, Prompt};
use crate::error::{ErrorKind, IndexError};

const NO_ANSWER: &str = "Unknown error or response.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Provider<'a> {
    /// One that takes the messages of a chat, as `OpenAI` does, with the name of the model.
    OpenAi(&'a str),
    /// The Converse API of Amazon Bedrock.
    Converse,
    /// One that takes a text, and whose answer is in this field.
    Text(&'a str),
}

impl<'a> Provider<'a> {
    /// That of the model `name`, whose answer is in `field` when the search says so.
    pub(super) fn of(name: &'a str, field: Option<&'a str>) -> Self {
        if let Some(field) = field {
            return Self::Text(field);
        }
        match name.split_once('/') {
            Some(("bedrock", _)) => Self::Text("completion"),
            Some(("cohere", _)) => Self::Text("text"),
            Some(("bedrock-converse", _)) => Self::Converse,
            _ => Self::OpenAi(name),
        }
    }

    /// The parameters of the call, which the connector puts into its request.
    pub(super) fn parameters(self, mut prompt: Prompt<'_>) -> Map<String, Value> {
        let mut parameters = Map::new();
        let mut put = |name: &str, value: String| parameters.insert(name.to_owned(), value.into());
        match self {
            Self::OpenAi(model) => {
                put("model", model.to_owned());
                put("messages", prompt.messages(Form::OpenAi));
            }
            Self::Converse => {
                if let Some(system) = prompt.system.take() {
                    put("system_prompt", system);
                }
                put("messages", prompt.messages(Form::Converse));
            }
            Self::Text(_) => {
                put("inputs", prompt.text());
            }
        }
        parameters
    }

    /// The answer in `said`, that of a `_predict`, or the error that the server has in its place.
    ///
    /// # Errors
    ///
    /// The server answers in another way than those of this kind do.
    pub(super) fn read(self, said: &Value) -> Result<Result<String, String>, IndexError> {
        let said = said.pointer("/inference_results/0/output/0/dataAsMap");
        let said = said.unwrap_or(&Value::Null);
        let text = |at: &str| said.pointer(at)?.as_str().map(str::to_owned);
        let (answer, error) = match self {
            Self::OpenAi(_) => (text("/choices/0/message/content"), text("/error/message")),
            Self::Converse => (
                text("/output/message/content/0/text"),
                text("/output/error/message"),
            ),
            Self::Text(field) => {
                let answer = said.get(field).and_then(Value::as_str);
                let error = || text("/error/message").unwrap_or_else(|| NO_ANSWER.to_owned());
                return Ok(answer.map(str::to_owned).ok_or_else(error));
            }
        };
        let answer = answer.map(Ok).or_else(|| error.map(Err));
        answer.ok_or_else(|| {
            let said = match said {
                Value::Null => json!({}),
                said => said.clone(),
            };
            IndexError::of(
                ErrorKind::IllegalStateException,
                format!("the model's answer has no text where [{self}] models have it: {said}"),
            )
        })
    }
}

impl std::fmt::Display for Provider<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::OpenAi(_) => "openai",
            Self::Converse => "bedrock-converse",
            Self::Text(field) => field,
        })
    }
}

#[cfg(test)]
mod tests;
