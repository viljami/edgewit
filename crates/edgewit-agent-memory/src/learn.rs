//! What a language model is asked about a conversation, and what its answers say: a summary, or facts.

use edgewit_ml::{Refusal, answer, fields::written, jsonpath::Path};
use serde_json::{Value, json};

use crate::{
    Words,
    config::Config,
    entry::{Message, write},
    strategy::{Sort, Strategy},
};

/// Where an answer has the text of a model, unless a container says otherwise.
const PATH: &str = "$.output.message.content[0].text";

const RESULT_PATH: &str = "llm_result_path";

/// How long a summary is, unless a container says otherwise.
const SUMMARY_WORDS: &str = "10";

const SYSTEM: &str = "system_prompt";

/// What a model gets that is told `system` and asked `user`.
pub(crate) fn asked(system: &str, user: String) -> Words {
    Words::from([
        (SYSTEM.to_owned(), system.to_owned()),
        ("user_prompt".to_owned(), user),
    ])
}

/// What the model gets that sums `messages` up.
#[must_use]
pub fn ask_summary(config: &Config, messages: &[Message]) -> Words {
    let own = config.parameters.get("session").and_then(Value::as_object);
    let own = own.into_iter().flatten();
    let own: Words = own
        .map(|(name, value)| (name.clone(), written(value)))
        .collect();
    let words = own
        .get("max_summary_size")
        .map_or(SUMMARY_WORDS, String::as_str);
    let user = format!(
        "Summarize the following conversation in no more than {words} words:\n```json\n{}\n```",
        write(messages.iter())
    );
    let mut asked = asked(include_str!("prompt/session.txt"), user);
    asked.insert("max_summary_size".to_owned(), words.to_owned());
    let own = own.into_iter().filter(|(name, _)| name != "user_prompt");
    asked.extend(own);
    asked
}

/// The language model for `strategy`, which can have one of its own.
#[must_use]
pub fn model(config: &Config, strategy: &Strategy) -> Option<String> {
    strategy.option("llm_id").or_else(|| config.llm.clone())
}

/// What the model gets that finds the facts in `messages` which `strategy` is about.
///
/// # Errors
///
/// The strategy has a prompt of its own that does not say how the answer is to look.
pub fn ask_facts(strategy: &Strategy, messages: &[Message]) -> Result<Words, Refusal> {
    let own = strategy.option(SYSTEM);
    if let Some(own) = &own
        && !(own.contains("\"facts\"") && own.contains("JSON"))
    {
        return Err(Refusal::bad(
            "Custom prompt must specify JSON response format with 'facts' array",
        ));
    }
    let (system, last) = match strategy.sort {
        Some(Sort::Preference) => (
            include_str!("prompt/preference.txt"),
            include_str!("prompt/enforce_preference.txt"),
        ),
        Some(Sort::Summary) => (
            include_str!("prompt/summary.txt"),
            include_str!("prompt/enforce.txt"),
        ),
        Some(Sort::Semantic) | None => (
            include_str!("prompt/semantic.txt"),
            include_str!("prompt/enforce.txt"),
        ),
    };
    let last = Message::of_user(last);
    let messages = write(messages.iter().chain([&last]));
    let user = format!(
        "Analyze the following conversation and extract information:\n```json\n{messages}\n```"
    );
    Ok(asked(own.as_deref().unwrap_or(system), user))
}

/// What a model said in `answer`, the answer of a prediction, where `strategy` or `config` say that it is.
///
/// # Errors
///
/// It is not there.
pub fn said(
    config: &Config,
    strategy: Option<&Strategy>,
    answer: &Value,
) -> Result<String, Refusal> {
    let own = strategy.and_then(|strategy| strategy.option(RESULT_PATH));
    let path = own.or_else(|| config.parameters.get(RESULT_PATH).map(written));
    let path = path.as_deref().unwrap_or(PATH);
    let data = &answer["inference_results"][0]["output"][0]["dataAsMap"];
    let found = Path::parse(path)?.read(data);
    found.as_ref().map(written).ok_or_else(|| {
        Refusal::status(
            400,
            format!(
                "LLM predict result cannot be extracted with current llm_result_path with reason: No results for path: {path}. Please check either your llm configuration or your llm_result_path setting in memory container configuration"
            ),
        )
    })
}

/// The list `name` of the object that a model `said`; empty without it.
pub(crate) fn listed(said: &str, name: &str) -> Result<Vec<Value>, Refusal> {
    let refused = || Refusal::status(500, format!("The model did not answer with [{name}]"));
    let mut found = answer::object(said).ok_or_else(refused)?;
    match found.remove(name) {
        None => Ok(Vec::new()),
        Some(Value::Array(list)) => Ok(list),
        Some(_) => Err(refused()),
    }
}

/// The facts in what a model `said`.
///
/// # Errors
///
/// It is no JSON object, or its `facts` are no list of texts.
pub fn facts(said: &str) -> Result<Vec<String>, Refusal> {
    let facts = listed(said, "facts")?.into_iter().map(|fact| match fact {
        Value::Array(_) | Value::Object(_) | Value::Null => Err(Refusal::status(
            500,
            "The model answered with a fact that is no text",
        )),
        fact => Ok(written(&fact)),
    });
    facts.collect()
}

/// The body of a prediction with `asked`.
#[must_use]
pub fn body(asked: &Words) -> Value {
    json!({"parameters": asked})
}

#[cfg(test)]
mod tests;
