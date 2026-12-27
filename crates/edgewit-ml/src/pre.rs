//! The built-in `pre_process_function`s: they turn the texts of a call into the parameters that the request of a
//! service has.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{Refusal, fields::written};

type Texts = BTreeMap<String, String>;

/// What texts get when an action names no function.
pub const DEFAULT: &str = "connector.pre_process.default.embedding";

/// The function that takes one text at a time.
pub const ONE_BY_ONE: &str = "connector.pre_process.bedrock.embedding";

/// What a call brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// The parameters themselves.
    Parameters(Texts),
    /// Texts, to embed them for example.
    Docs(Vec<Value>),
    /// Texts to compare with a query.
    Similarity { query: String, docs: Vec<Value> },
}

/// What a function makes of its input.
enum Function {
    /// All texts, as a list in this parameter.
    List(&'static str),
    /// The first text, in this parameter.
    First(&'static str, &'static str),
    /// The first text and, if there is one, the second, which is an image.
    TextAndImage,
    /// A text, image, audio or video, as the object in the first text says.
    Nova,
    Rerank,
    BedrockRerank,
}

fn function(name: &str) -> Option<Function> {
    let name = name.strip_prefix("connector.pre_process.")?;
    Some(match name {
        "cohere.embedding" => Function::List("texts"),
        "cohere.multimodal_embedding" => Function::List("images"),
        "openai.embedding" | "default.embedding" => Function::List("input"),
        "bedrock.embedding" | "bedrock.nova.text_embedding" => Function::First("inputText", "text"),
        "bedrock.nova.image_embedding" => Function::First("inputImage", "image"),
        "bedrock.nova.video_embedding" => Function::First("inputVideo", "video"),
        "bedrock.nova.audio_embedding" => Function::First("inputAudio", "audio"),
        "bedrock.multimodal_embedding" => Function::TextAndImage,
        "bedrock.nova.embedding" => Function::Nova,
        "cohere.rerank" | "default.rerank" => Function::Rerank,
        "bedrock.rerank" => Function::BedrockRerank,
        _ => return None,
    })
}

/// Whether there is a function with this name.
#[must_use]
pub fn is_known(name: &str) -> bool {
    function(name).is_some()
}

/// The parameters that `name` makes of `input`. Parameters stay as they are.
///
/// # Errors
///
/// It is not the input that the function takes.
pub fn run(name: &str, input: &Input) -> Result<Texts, Refusal> {
    let function = function(name)
        .ok_or_else(|| Refusal::bad(format!("There is no pre_process_function [{name}]")))?;
    let takes_similarity = matches!(function, Function::Rerank | Function::BedrockRerank);
    let made = match input {
        Input::Parameters(parameters) => return Ok(parameters.clone()),
        Input::Similarity { query, docs } if takes_similarity => match function {
            Function::Rerank => json!({"query": query, "documents": docs, "top_n": docs.len()}),
            _ => bedrock_rerank(query, docs),
        },
        Input::Docs(docs) if !takes_similarity => of_docs(&function, docs)?,
        _ if takes_similarity => {
            return Err(Refusal::bad(
                "This pre_process_function can only support TextSimilarityInputDataSet",
            ));
        }
        _ => {
            return Err(Refusal::bad(
                "This pre_process_function can only support TextDocsInputDataSet which including a list of string \
                 with key 'text_docs'",
            ));
        }
    };
    let made = made.as_object().into_iter().flatten();
    Ok(made
        .map(|(name, value)| (name.clone(), written(value)))
        .collect())
}

fn of_docs(function: &Function, docs: &[Value]) -> Result<Value, Refusal> {
    let first = |what: &str| {
        let first = docs.first().filter(|first| !first.is_null());
        first.ok_or_else(|| Refusal::bad(format!("No input {what} provided")))
    };
    Ok(match function {
        Function::List(name) => json!({*name: docs}),
        Function::First(name, what) => json!({*name: first(what)?}),
        Function::TextAndImage => match docs {
            [] | [Value::Null] => {
                return Err(Refusal::bad("No input text or image provided"));
            }
            [text] => json!({"inputText": text}),
            [text, image, ..] => json!({"inputText": text, "inputImage": image}),
        },
        _ => {
            let input = first("text")?;
            let parts: Option<Value> = input
                .as_str()
                .and_then(|text| serde_json::from_str(text).ok());
            let named = ["text", "image", "video", "audio"]
                .into_iter()
                .find_map(|name| Some((name, parts.as_ref()?.get(name)?)));
            let (name, content) = named.unwrap_or(("text", input));
            json!({name: content})
        }
    })
}

fn bedrock_rerank(query: &str, docs: &[Value]) -> Value {
    let source = |text: &Value| {
        json!({
            "type": "INLINE",
            "inlineDocumentSource": {"type": "TEXT", "textDocument": {"text": text}},
        })
    };
    json!({
        "queries": [{"type": "TEXT", "textQuery": {"text": query}}],
        "sources": docs.iter().map(source).collect::<Vec<_>>(),
        "numberOfResults": docs.len(),
    })
}

#[cfg(test)]
mod tests;
