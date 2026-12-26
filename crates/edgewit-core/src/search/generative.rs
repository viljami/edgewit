//! `generative_qa_parameters` in the `ext` of a search (ADR 0350): the question that a model is to answer out of the hits,
//! which the processor `retrieval_augmented_generation` reads.
//! <https://docs.opensearch.org/3.10/vector-search/ai-search/conversational-search/>

use serde_json::{Map, Value};

use super::ubi::text;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind, Node},
};

pub const NAME: &str = "generative_qa_parameters";

/// A part of what the user says, besides a plain question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Text(String),
    Image { format: String, source: Picture },
    Document(Document),
}

/// Where an image is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// In the request, as Base64.
    Data(String),
    Url(String),
}

/// A file, as Base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub format: String,
    pub name: String,
    pub data: String,
}

/// What a search says about the answer that it wants. A request can change most of what the pipeline says.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Parameters {
    pub memory_id: Option<String>,
    pub llm_model: Option<String>,
    pub llm_question: Option<String>,
    pub system_prompt: Option<String>,
    pub user_instructions: Option<String>,
    pub llm_response_field: Option<String>,
    /// How many hits the model gets; `None` for all.
    pub context_size: Option<i32>,
    /// How many earlier messages the model gets.
    pub message_size: Option<i32>,
    /// What the user says, of all `llm_messages`.
    pub blocks: Vec<Block>,
}

impl Parameters {
    /// Those in `search`, the body of a search, if there are any.
    ///
    /// # Errors
    ///
    /// Those of [`parse`].
    pub fn of(search: &Map<String, Value>) -> Result<Option<Self>, IndexError> {
        let given = search.get("ext").and_then(|ext| ext.get(NAME));
        let given = given.map(|given| json_tree::parse(&given.to_string()));
        let given = given.transpose().map_err(IndexError::parse)?;
        given.as_ref().map(parse).transpose()
    }
}

/// Parses `{"llm_question": "...", "memory_id": "..."}`. As in OpenSearch, nobody looks at names that it does not know.
///
/// # Errors
///
/// OpenSearch's for a value of another kind, and for a search that asks nothing.
pub fn parse(node: &Node) -> Result<Parameters, IndexError> {
    let fields = node.fields().ok_or_else(|| expect("START_OBJECT", node))?;
    let mut given = Parameters::default();
    for Field { name, value, .. } in fields {
        let part = match name.as_str() {
            "memory_id" => &mut given.memory_id,
            "llm_model" => &mut given.llm_model,
            "llm_question" => &mut given.llm_question,
            "system_prompt" => &mut given.system_prompt,
            "user_instructions" => &mut given.user_instructions,
            "llm_response_field" => &mut given.llm_response_field,
            "context_size" => {
                given.context_size = number(value)?;
                continue;
            }
            "message_size" => {
                given.message_size = number(value)?;
                continue;
            }
            // How long a call may take is up to the connector.
            "timeout" => {
                number(value)?;
                continue;
            }
            "llm_messages" => {
                let Kind::Array(messages) = &value.kind else {
                    return Err(expect("START_ARRAY", value));
                };
                let blocks = messages
                    .iter()
                    .map(message)
                    .collect::<Result<Vec<_>, _>>()?;
                given.blocks = blocks.concat();
                continue;
            }
            _ => continue,
        };
        *part = Some(text(value)?);
    }
    let is_empty = given.llm_question.as_deref().is_none_or(str::is_empty);
    if is_empty && given.blocks.is_empty() {
        return Err(IndexError::illegal_argument(
            "At least one of llm_question or llm_messages must be provided.",
        ));
    }
    Ok(given)
}

fn expect(token: &str, node: &Node) -> IndexError {
    let found = node.token();
    let what =
        format!("Failed to parse object: expecting token of type [{token}] but found [{found}]");
    IndexError::parsing(what, node.pos)
}

/// A whole number, or a text with one. As in OpenSearch, -1 stands for none.
fn number(value: &Node) -> Result<Option<i32>, IndexError> {
    let text = text(value)?;
    let number = text.parse::<i32>();
    let number = number.map_err(|_| IndexError::number_format(&text))?;
    Ok(Some(number).filter(|number| *number != -1))
}

/// What a message says. Whoever says it, the model hears it from the user.
fn message(node: &Node) -> Result<Vec<Block>, IndexError> {
    let Kind::Object(_) = node.kind else {
        let (pos, token) = (node.pos, node.token());
        return Err(IndexError::of(
            ErrorKind::XContentParseException,
            format!(
                "[{}:{}] Expected [START_OBJECT], got {token}",
                pos.line, pos.col
            ),
        ));
    };
    let message = node.to_value();
    if message.get("role").is_none() {
        return Err(wrong("message must have role."));
    }
    let content = message.get("content");
    let content = content.ok_or_else(|| wrong("message must have content."))?;
    let content = content
        .as_array()
        .ok_or_else(|| wrong("the content of a message must be a list"))?;
    let blocks = content.iter().map(block);
    blocks.filter_map(Result::transpose).collect()
}

fn wrong(reason: &str) -> IndexError {
    IndexError::illegal_argument(reason)
}

/// One part of a message; `None` for one of a kind that nobody knows.
fn block(part: &Value) -> Result<Option<Block>, IndexError> {
    if let Some(text) = part.get("text") {
        let text = text.as_str();
        let text = text.ok_or_else(|| wrong("the text of a message must be a string"))?;
        return Ok(Some(Block::Text(text.to_owned())));
    }
    if let Some(image) = part.get("image") {
        let source = match (word(image, "data"), word(image, "url")) {
            (Some(data), _) => Picture::Data(data),
            (None, Some(url)) => Picture::Url(url),
            (None, None) => return Err(wrong("data or url not found in imageBlock.")),
        };
        let format = word(image, "format");
        let format = format.ok_or_else(|| wrong("format not found in the image block."))?;
        return Ok(Some(Block::Image { format, source }));
    }
    let Some(document) = part.get("document") else {
        return Ok(None);
    };
    let field = |name: &str| {
        let missing = || wrong(&format!("{name} not found in the document block."));
        word(document, name).ok_or_else(missing)
    };
    Ok(Some(Block::Document(Document {
        format: field("format")?,
        name: field("name")?,
        data: field("data")?,
    })))
}

fn word(block: &Value, name: &str) -> Option<String> {
    block.get(name)?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests;
