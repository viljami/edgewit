//! What a model is asked: the parameters of its connector, among them a `prompt` that explains the tools to models
//! without an interface for them.

use edgewit_ml::{
    Refusal,
    agent::Llm,
    template::{fill, quoted},
};

use crate::{
    Params,
    catalog::Offer,
    interface::{self, SAID_ANSWER, SAID_QUESTION, TOOL_TEMPLATE, replaced},
    is_on,
};

pub const PROMPT: &str = "prompt";
pub const SYSTEM: &str = "system_prompt";
pub const QUESTION: &str = "question";

/// How the outcome of a tool goes into the prompt.
pub const TOOL_RESPONSE: &str = "prompt.tool_response";

const PREFIX: &str = "prompt.prefix";
const DESCRIPTIONS: &str = "tool_descriptions";
const NAMES: &str = "tool_names";
const HISTORY: &str = "chat_history";
const WRITTEN_HISTORY: &str = "_chat_history";

const TEMPLATE: &str = "\n\nHuman:${parameters.prompt.prefix}\n\n${parameters.prompt.suffix}\n\n\
                        Human: follow RESPONSE FORMAT INSTRUCTIONS\n\nAssistant:";

/// What the prompt is made of, unless the agent or a request says something else. The texts are those of OpenSearch.
const PARTS: [(&str, &str); 4] = [
    (PREFIX, include_str!("prompt/prefix.txt")),
    ("prompt.suffix", include_str!("prompt/suffix.txt")),
    (
        "prompt.format_instruction",
        include_str!("prompt/format.txt"),
    ),
    (TOOL_RESPONSE, include_str!("prompt/tool_response.txt")),
];

/// What the model is asked to do when an agent ends before it has an answer.
const SUMMARY: &str = include_str!("prompt/summary.txt");

const STOP: &str = r#"["\nObservation:","\n\tObservation:"]"#;
const STOP_SEQUENCES: &str = r#"["\n\nHuman:","\nObservation:","\n\tObservation:","\nObservation","\n\tObservation","\n\nQuestion"]"#;

/// Placeholders that count as empty without a value.
const OPTIONAL: [&str; 4] = ["context", "examples", HISTORY, "opensearch_indices"];

const HISTORY_PREFIX: &str = "Human:CONVERSATION HISTORY WITH AI ASSISTANT\n----------------------------\nBelow is \
                              Chat History between Human and AI which sorted by time with asc order:\n";

/// What was said before `question`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub question: String,
    pub answer: String,
}

/// Those of `said` that have an answer, as text.
#[must_use]
pub fn transcript(said: &[Said]) -> String {
    let lines = said.iter().filter(|said| !said.answer.is_empty());
    lines
        .flat_map(|said| ["Human:", &said.question, "\nAssistant:", &said.answer, "\n"])
        .collect()
}

/// Puts what was said before into `params`, as the interface of the model or the prompt has it.
pub fn remember(params: &mut Params, said: &[Said]) {
    let said: Vec<&Said> = said.iter().filter(|said| !said.answer.is_empty()).collect();
    if said.is_empty() {
        return;
    }
    let (Some(question), Some(answer)) = (params.get(SAID_QUESTION), params.get(SAID_ANSWER))
    else {
        let prefix = params.get("prompt.chat_history_prefix");
        let prefix = prefix.map_or(HISTORY_PREFIX, String::as_str);
        let said: Vec<Said> = said.into_iter().cloned().collect();
        let history = format!("{prefix}{}", transcript(&said));
        params.insert(HISTORY.to_owned(), history);
        return;
    };
    let start = "${_chat_history.message.";
    let written = |template: &str, name: &str, text: &str| {
        replaced(template, start, &[(name.to_owned(), quoted(text))]) + ", "
    };
    let history: String = said
        .into_iter()
        .flat_map(|said| {
            [
                written(question, "question", &said.question),
                written(answer, "response", &said.answer),
            ]
        })
        .collect();
    params.insert(HISTORY.to_owned(), history.clone());
    params.insert(WRITTEN_HISTORY.to_owned(), history);
}

/// The parameters for `llm` in a request with `params`, and the time as `now` writes it with a pattern.
#[must_use]
pub fn parameters(llm: &Llm, params: Params, now: &dyn Fn(Option<&str>) -> String) -> Params {
    let mut all = llm.parameters.clone().unwrap_or_default();
    all.insert("agent_type".to_owned(), "chat".to_owned());
    all.extend(params);
    let has_system = all.contains_key(SYSTEM);
    let mut otherwise = |name: &str, value: &str| {
        let value = value.trim_end_matches('\n').to_owned();
        all.entry(name.to_owned()).or_insert(value);
    };
    for (name, value) in PARTS {
        otherwise(name, value);
    }
    otherwise("stop", STOP);
    otherwise("stop_sequences", STOP_SEQUENCES);
    otherwise(SYSTEM, "You are a helpful assistant.");
    if is_on(&all, "inject_datetime") {
        let time = now(all.get("datetime_format").map(String::as_str));
        let names = if has_system {
            &[SYSTEM][..]
        } else {
            &[SYSTEM, PREFIX]
        };
        for name in names {
            if let Some(text) = all.get_mut(*name) {
                *text = format!("{text}\n\nCurrent date and time: {time}");
            }
        }
    }
    all
}

/// Explains `offers` in `params`, and gives the prompt, in which `${parameters.scratchpad}` is still to be filled in.
///
/// # Errors
///
/// A text leads back to itself.
pub fn compose(params: &mut Params, offers: &[Offer]) -> Result<String, Refusal> {
    let has_interface = params.contains_key(TOOL_TEMPLATE);
    interface::offer(params, offers)?;
    for name in OPTIONAL {
        params.entry(name.to_owned()).or_default();
    }
    let mut all = params.clone();
    if has_interface {
        for name in [DESCRIPTIONS, NAMES] {
            params.entry(name.to_owned()).or_default();
        }
        all.clone_from(params);
    } else {
        let part = |name: &str, otherwise: &'static str| {
            params
                .get(name)
                .map_or(otherwise, String::as_str)
                .to_owned()
        };
        let (before, after) = (
            part("agent.tools.tool.prefix", "<tool>\n"),
            part("agent.tools.tool.suffix", "\n</tool>\n"),
        );
        let mut described = part(
            "agent.tools.prefix",
            "You have access to the following tools defined in <tools>: \n<tools>\n",
        );
        for Offer {
            name, description, ..
        } in offers
        {
            described.extend([&before, name, ": ", description, &after].map(|text: &str| text));
        }
        described += &part("agent.tools.suffix", "</tools>\n");
        let names: Vec<&str> = offers.iter().map(|offer| offer.name.as_str()).collect();
        all.entry(DESCRIPTIONS.to_owned()).or_insert(described);
        all.entry(NAMES.to_owned()).or_insert(names.join(", "));
    }
    let template = params.get(PROMPT).map_or(TEMPLATE, String::as_str);
    all.remove(PROMPT);
    all.remove("scratchpad");
    fill(template, "parameters", &all)
}

/// What the model is asked with `params` when an agent ends after these `steps` without an answer.
#[must_use]
pub fn summary(params: &Params, steps: &[String]) -> Params {
    let mut params = params.clone();
    let question = params.get(QUESTION).cloned().unwrap_or_default();
    let steps = steps.join("\n");
    let prompt = format!("Question: {question}\n\nCompleted Steps:\n{steps}");
    params.insert(PROMPT.to_owned(), prompt);
    params.insert(SYSTEM.to_owned(), SUMMARY.trim_end().to_owned());
    params
}

#[cfg(test)]
mod tests;
