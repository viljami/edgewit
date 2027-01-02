//! The tool that lets a model write a query for a question (`QueryPlanningTool`): what the model is asked, and the query in
//! what it answers. The prompts are OpenSearch's.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/agents-tools/tools/query-planning-tool/>

use edgewit_ml::{Refusal, template::fill};
use serde_json::{Map, Value, json};

use crate::Params;

/// The query of a model that has none.
const ALL: &str = r#"{"size":10,"query":{"match_all":{}}}"#;

/// Where a system prompt has the query to answer with when there is no better one.
const FALLBACK: &str = "{{FALLBACK_QUERY}}";

/// What an agent keeps for its own model, which the one of this tool is not to see.
const OF_AGENT: [&str; 4] = ["_chat_history", "_tools", "_interactions", "tool_configs"];

/// How much of a field of the sample document a model gets to see.
const SHOWN: usize = 250;

/// How the tool finds the template that the query is to be like.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Templates {
    /// It has one of its own.
    Own,
    /// A model chooses among the stored ones that this list in JSON describes.
    Stored(String),
}

/// The tool, as an agent sets it up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planner {
    templates: Templates,
    fallback: String,
}

/// What a query is planned for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    params: Params,
    pub index: String,
}

/// The text of the parameter `name`, as a text in JSON.
fn quote(text: &str) -> String {
    Value::from(text).to_string()
}

impl Planner {
    /// The tool with the parameters `made`.
    ///
    /// # Errors
    ///
    /// A `generation_type` that there is not, or `search_templates` that lack something.
    pub fn new(made: &Params) -> Result<Self, Refusal> {
        let kind = made.get("generation_type").map_or("", String::as_str);
        let templates = match kind {
            "" | "llmGenerated" => Templates::Own,
            "user_templates" => {
                let given = made.get("search_templates").ok_or_else(|| {
                    Refusal::bad(
                        "search_templates field is required when generation_type is 'user_templates'",
                    )
                })?;
                check(given)?;
                Templates::Stored(quote(given))
            }
            _ => {
                return Err(Refusal::bad(format!(
                    "Invalid generation type: {kind}. The current supported types are llmGenerated and user_templates."
                )));
            }
        };
        let fallback = made.get("fallback_query").map_or(ALL, String::as_str);
        Ok(Self {
            templates,
            fallback: fallback.to_owned(),
        })
    }

    /// What a model is asked to choose a stored template with, if one is to be chosen.
    #[must_use]
    pub fn choice(&self, question: &Question) -> Option<Params> {
        let Templates::Stored(templates) = &self.templates else {
            return None;
        };
        let mut params = question.params.clone();
        let or = |name: &str, otherwise: &str| {
            let given = question.params.get(name).map(String::as_str);
            given.unwrap_or(otherwise).to_owned()
        };
        let system = include_str!("planner/choose_system.txt");
        let user = include_str!("planner/choose_user.txt");
        params.extend([
            (
                "system_prompt".to_owned(),
                or("template_selection_system_prompt", system),
            ),
            (
                "user_prompt".to_owned(),
                or("template_selection_user_prompt", user),
            ),
            ("search_templates".to_owned(), templates.clone()),
        ]);
        Some(params)
    }

    /// What a model is asked to write the query with: for an index with the mappings `mappings` and the document `sample`, at
    /// the time `now`, like the stored `template` if one was chosen.
    #[must_use]
    pub fn asked(
        &self,
        question: Question,
        template: Option<&str>,
        (mappings, sample): (&Value, Option<&Map<String, Value>>),
        now: &str,
    ) -> Params {
        let mut params = question.params;
        let or = |params: &Params, name: &str, otherwise: &str| {
            let given = params.get(name).map(String::as_str);
            given.unwrap_or(otherwise).to_owned()
        };
        let system = include_str!("planner/system.txt");
        let quoted = quote(&self.fallback);
        let system = or(&params, "query_planner_system_prompt", system)
            .replace(FALLBACK, &quoted[1..quoted.len() - 1]);
        let user = include_str!("planner/user.txt");
        let user = or(&params, "query_planner_user_prompt", user);
        let own = include_str!("planner/template.txt");
        let template = template.map_or_else(|| own.to_owned(), quote);
        if let Some(fields) = params.get_mut("query_fields") {
            *fields = quote(fields);
        }
        let sample = sample.filter(|sample| !sample.is_empty());
        let sample = sample.map_or_else(|| "null".to_owned(), |sample| quote(&short(sample)));
        for (name, value) in [
            ("system_prompt", system),
            ("user_prompt", user),
            ("template", template),
            ("fallback_query", self.fallback.clone()),
            ("current_time", quote(now)),
            ("index_mapping", quote(&mappings.to_string())),
            ("sample_document", sample),
        ] {
            params.insert(name.to_owned(), value);
        }
        params
    }

    /// The query in the `answer` of a model that was `asked`.
    ///
    /// # Errors
    ///
    /// The query for a model without an answer leads back to itself.
    pub fn query(&self, answer: &str, asked: &Params) -> Result<String, Refusal> {
        if is_nothing(answer) {
            return fill(&self.fallback, "parameters", asked);
        }
        let start = answer.find('{').map(|at| &answer[at..]);
        let object = start.and_then(|text| {
            let mut read =
                serde_json::Deserializer::from_str(text).into_iter::<Map<String, Value>>();
            read.next()?.ok()
        });
        Ok(object.map_or_else(|| ALL.to_owned(), |object| json!(object).to_string()))
    }
}

/// Whether a model answered nothing.
#[must_use]
pub fn is_nothing(answer: &str) -> bool {
    answer.trim().is_empty() || answer == "null"
}

impl Question {
    /// What the tool is given.
    ///
    /// # Errors
    ///
    /// It has no question or no index.
    pub fn new(read: &Params) -> Result<Self, Refusal> {
        let (Some(index), true) = (read.get("index_name"), read.contains_key("question")) else {
            return Err(Refusal::bad(
                "Validation error: missing or empty required parameters — index_name, question.",
            ));
        };
        let index = index.clone();
        let mut params = read.clone();
        params.retain(|name, _| !OF_AGENT.contains(&name.as_str()));
        Ok(Self { params, index })
    }
}

/// Checks the list of stored templates that a model is to choose from.
fn check(given: &str) -> Result<(), Refusal> {
    let templates: Vec<Params> = serde_json::from_str(given)
        .map_err(|err| Refusal::bad(format!("search_templates is no list of templates: {err}")))?;
    for template in templates {
        for name in ["template_id", "template_description"] {
            if template.get(name).is_none_or(|text| text.trim().is_empty()) {
                let why = format!("search_templates field entries must have a {name}");
                return Err(Refusal::bad(why));
            }
        }
    }
    Ok(())
}

/// The fields of the document `sample` as texts, the long ones cut.
fn short(sample: &Map<String, Value>) -> String {
    let cut = |value: &Value| {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        match text.char_indices().nth(SHOWN) {
            Some((end, _)) => format!("[truncated]{}", &text[..end]),
            None => text,
        }
    };
    let fields = sample
        .iter()
        .map(|(name, value)| (name.clone(), cut(value)));
    let fields: Params = fields.collect();
    json!(fields).to_string()
}

#[cfg(test)]
mod tests;
