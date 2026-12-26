//! An agent that plans: a model writes the steps to an answer, another agent does the first of them, and the model
//! looks at what came of it and plans again, until it has the answer.

use edgewit_ml::{Refusal, agent::INTERFACE, template::fill};
use serde_json::{Map, Value, json};

use crate::{
    Params,
    catalog::Offer,
    interface::{Interface, TEXT},
    is_on,
    output::part,
    prompt::{PROMPT, QUESTION, SYSTEM, Said},
    reply,
    usage::Usage,
};

/// What a request gets back of the agent that does the steps.
const MEMORY: &str = "executor_agent_memory_id";
const MESSAGE: &str = "executor_agent_parent_interaction_id";

const STEPS: &str = "steps";
const DONE: &str = "completed_steps";
const RESULT: &str = "result";
const RESPONSE: &str = "response";
const MOST: &str = "max_steps";
const EXECUTOR_SYSTEM: &str = "executor_system_prompt";

/// How many steps an agent takes at most, unless a request says otherwise.
const DEFAULT_MOST: u32 = 20;

/// What the model is told, and the parameters that take its place.
const FIRST: (&str, &str) = (
    "planner_prompt_template",
    "${parameters.tools_prompt} \n${parameters.planner_prompt} \nObjective: ```${parameters.user_prompt}``` \n\n\
     Remember: Respond only in JSON format following the required schema.",
);
const WITH_HISTORY: (&str, &str) = (
    "planner_with_history_template",
    "${parameters.tools_prompt} \n${parameters.planner_prompt} \nObjective: ```${parameters.user_prompt}``` \n\n\
     You have currently executed the following steps: \n[${parameters.completed_steps}] \n\n\
     Remember: Respond only in JSON format following the required schema.",
);
const AGAIN: (&str, &str) = (
    "reflect_prompt_template",
    "${parameters.tools_prompt} \n${parameters.planner_prompt} \n\nObjective: ```${parameters.user_prompt}```\n\n\
     Previous plan:\n[${parameters.steps}] \n\n\
     You have currently executed the following steps: \n[${parameters.completed_steps}] \n\n\
     ${parameters.reflect_prompt} \n\n.Remember: Respond only in JSON format following the required schema.",
);
const PLANNER: (&str, &str) = (
    "planner_prompt",
    "For the given objective, generate a step-by-step plan composed of simple, self-contained steps. The final step \
     should directly yield the final answer. Avoid unnecessary steps.",
);
const REFLECT: (&str, &str) = (
    "reflect_prompt",
    "Update your plan based on the latest step results. If the task is complete, return the final answer. Otherwise, \
     include only the remaining steps. Do not repeat previously completed steps.",
);

const TOOLS_BEGIN: &str = "In this environment, you have access to the tools listed below. Use these tools to create your \
     plan, and do not reference or use any tools not listed here.\n";
const TOOLS_END: &str =
    "No other tools are available. Do not invent tools. Only use tools to create the plan.\n\n";

/// What the model wants after an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// This step done.
    Do(String),
    /// Nothing more: this is the answer of the agent.
    Answer(String),
}

/// A plan on its way.
#[derive(Debug, Clone)]
pub struct Plan {
    params: Params,
    interface: Option<Interface>,
    /// The steps that were done, each followed by what came of it.
    done: Vec<String>,
    count: u32,
    most: u32,
}

fn written(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// How the model has to answer; `more` is said about the result, and `rules` are added.
fn format(more: Option<&str>, rules: Option<&str>) -> String {
    let example = more.map_or(include_str!("plan/example.txt"), |_| "");
    include_str!("plan/format.txt")
        .replace("${example}", example)
        .replace("${rules}", rules.unwrap_or_default())
        .replace("${override}", more.unwrap_or_default())
}

/// What the model is told about its job.
fn system(params: &Params) -> String {
    let given = |name: &str| {
        let text = params.get(name).map(String::as_str);
        text.filter(|text| !text.is_empty())
    };
    let own = [
        "planner_system_prompt_prefix",
        "result_expand_and_override",
        "important_rules_expand",
    ]
    .map(given);
    let (prefix, core) = (
        include_str!("plan/prefix.txt"),
        include_str!("plan/core.txt"),
    );
    if own == [None; 3] {
        let otherwise = || {
            let format = format(None, None);
            [prefix, core, &format, include_str!("plan/final.txt")].concat()
        };
        return given(SYSTEM).map_or_else(otherwise, str::to_owned);
    }
    let [first, more, rules] = own;
    let first = first.unwrap_or(prefix);
    format!("{first}\n{core}\n{}", format(more, rules))
}

/// The object in `text`, which can have words around it.
fn object(text: &str) -> Result<Map<String, Value>, Refusal> {
    let text = text.trim();
    let inside = || {
        if let Some((_, rest)) = text.split_once("```json") {
            return rest.rsplit_once("```").map_or(rest, |(inside, _)| inside);
        }
        match (text.find('{'), text.rfind('}')) {
            (Some(start), Some(end)) if start < end => &text[start..=end],
            _ => text,
        }
    };
    let object = |text: &str| serde_json::from_str(text.trim()).ok();
    object(text)
        .or_else(|| object(inside()))
        .ok_or_else(|| Refusal {
            kind: "illegal_state_exception",
            ..Refusal::status(500, "Failed to parse LLM output due to invalid JSON")
        })
}

impl Plan {
    /// A plan for a request with `params`, after what was `said` before, for an agent with the tools `offers`. `now`
    /// writes the time with a pattern.
    ///
    /// # Errors
    ///
    /// There is no question, or a parameter cannot be used.
    pub fn new(
        mut params: Params,
        said: &[Said],
        offers: &[Offer],
        now: &dyn Fn(Option<&str>) -> String,
    ) -> Result<Self, Refusal> {
        let question = params.get(QUESTION).cloned();
        let question = question.ok_or_else(|| Refusal::bad("[question] is missing"))?;
        let interface = Interface::of(&params)?;
        if interface == Some(Interface::Gemini) {
            return Err(Refusal {
                kind: "m_l_exception",
                ..Refusal::status(
                    500,
                    format!("Unsupported llm interface: {}", params[INTERFACE]),
                )
            });
        }
        if let Some(interface) = interface
            && params.get(TEXT).is_none_or(String::is_empty)
        {
            let mut all = Params::new();
            interface.configure(&mut all);
            params.extend(all.remove_entry(TEXT));
        }
        let most = match params.get(MOST) {
            Some(text) => text.trim().parse(),
            None => Ok(DEFAULT_MOST),
        };
        let most = most.map_err(|_| Refusal::bad(format!("[{MOST}] must be a number")))?;
        params.insert(SYSTEM.to_owned(), system(&params));
        let time = is_on(&params, "inject_datetime").then(|| {
            let time = now(params.get("datetime_format").map(String::as_str));
            format!("\n\nCurrent date and time: {time}")
        });
        let time = time.unwrap_or_default();
        let executor = params.get(EXECUTOR_SYSTEM).map(String::as_str);
        let executor = executor.unwrap_or(include_str!("plan/executor.txt"));
        params.insert(EXECUTOR_SYSTEM.to_owned(), format!("{executor}{time}"));
        for (name, text) in [PLANNER, REFLECT] {
            params
                .entry(name.to_owned())
                .or_insert_with(|| text.to_owned());
        }
        let form = format(None, None);
        params.insert("plan_execute_reflect_response_format".to_owned(), form);
        params.insert("user_prompt".to_owned(), question);
        params.insert(
            "no_escape_params".to_owned(),
            "tool_configs,_tools".to_owned(),
        );
        let tools = offers
            .iter()
            .zip(1..)
            .map(|(offer, at)| format!("Tool {at} - {}: {}\n\n", offer.name, offer.description));
        let tools = tools.collect::<Vec<String>>().concat();
        let tools = [TOOLS_BEGIN, &tools, TOOLS_END].concat();
        params.insert("tools_prompt".to_owned(), tools);
        let said = said.iter().filter(|said| !said.answer.is_empty());
        let done: Vec<String> = said
            .flat_map(|said| [said.question.clone(), said.answer.clone()])
            .collect();
        let mut plan = Self {
            params,
            interface,
            done,
            count: 0,
            most,
        };
        if plan.done.is_empty() {
            plan.ask((FIRST.0, &format!("{}{time}", FIRST.1)))?;
        } else {
            plan.ask(WITH_HISTORY)?;
        }
        Ok(plan)
    }

    /// Writes the prompt, by the `template` in a parameter or by this one.
    fn ask(&mut self, (name, template): (&str, &str)) -> Result<(), Refusal> {
        self.params.remove(PROMPT);
        self.params.insert(DONE.to_owned(), self.done.join(", "));
        let template = self.params.get(name).map_or(template, String::as_str);
        let prompt = fill(template, "parameters", &self.params)?;
        self.params.insert(PROMPT.to_owned(), prompt);
        Ok(())
    }

    /// What the model is asked.
    #[must_use]
    pub fn params(&self) -> &Params {
        &self.params
    }

    #[must_use]
    pub fn interface(&self) -> Option<Interface> {
        self.interface
    }

    /// Whether it took so many steps that it has to end.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.count >= self.most
    }

    /// What the model said in `answer`.
    fn said(&self, answer: &Map<String, Value>) -> Result<String, Refusal> {
        if let (1, Some(text)) = (answer.len(), answer.get(RESPONSE)) {
            return Ok(written(text));
        }
        if self.params.get(TEXT).is_none_or(String::is_empty) {
            return Err(Refusal::bad(
                "llm_response_filter not found. Please provide the path to the model output.",
            ));
        }
        let found = reply::found(&self.params, TEXT, &answer.clone().into(), None)?;
        let missing = || reply::unreadable(&self.params[TEXT]);
        Ok(written(&found.ok_or_else(missing)?))
    }

    /// Reads the plan that the model wrote.
    ///
    /// # Errors
    ///
    /// It is none.
    pub fn hear(&mut self, answer: &Map<String, Value>) -> Result<Turn, Refusal> {
        let plan = object(&self.said(answer)?)?;
        let result = plan.get(RESULT).filter(|result| !result.is_null());
        let steps = plan.get(STEPS).and_then(Value::as_array);
        if result.is_none() && steps.is_none() {
            let reason = "Missing required fields 'steps' and 'result' in JSON response";
            return Err(Refusal::bad(reason));
        }
        if let Some(result) = result.map(written).filter(|text| !text.is_empty()) {
            return Ok(Turn::Answer(result));
        }
        let steps: Vec<String> = steps.into_iter().flatten().map(written).collect();
        let Some(first) = steps.first().cloned() else {
            return Err(Refusal::bad("the plan has neither steps nor a result"));
        };
        self.params.insert(STEPS.to_owned(), steps.join(", "));
        Ok(Turn::Do(first))
    }

    /// What the agent that does `step` is asked.
    #[must_use]
    pub fn request(&self, step: &str) -> Params {
        let mut asked = Params::from([
            (QUESTION.to_owned(), step.to_owned()),
            ("include_token_usage".to_owned(), "true".to_owned()),
        ]);
        for (from, to, otherwise) in [
            (MEMORY, "memory_id", None),
            (EXECUTOR_SYSTEM, SYSTEM, None),
            (TEXT, TEXT, None),
            ("executor_max_iterations", "max_iteration", Some("20")),
            (
                "executor_message_history_limit",
                "message_history_limit",
                Some("10"),
            ),
        ] {
            let value = self.params.get(from).map(String::as_str).or(otherwise);
            asked.extend(value.map(|value| (to.to_owned(), value.to_owned())));
        }
        if self.interface.is_some() {
            // OpenSearch gives it to other models too, which then hear nothing of the tools.
            asked.insert(PROMPT.to_owned(), step.to_owned());
        }
        asked
    }

    /// Notes what came of `step`: `parts` are the answer of the agent that did it. Gives its text, and has the model
    /// plan again.
    ///
    /// # Errors
    ///
    /// There is no text.
    pub fn learn(&mut self, step: &str, parts: &[Value]) -> Result<String, Refusal> {
        let mut text = None;
        for part in parts {
            let kept = match part["name"].as_str() {
                Some("memory_id") => MEMORY,
                Some("parent_interaction_id") => MESSAGE,
                Some("token_usage") => continue,
                _ => {
                    text = brought(&part["dataAsMap"]).or(text);
                    continue;
                }
            };
            self.params
                .insert(kept.to_owned(), written(&part["result"]));
        }
        let text = text.ok_or_else(|| Refusal {
            kind: "illegal_state_exception",
            ..Refusal::status(500, "No valid response found in ReAct agent output")
        })?;
        self.count += 1;
        let at = self.count;
        self.done
            .push(format!("\n<step-{at}>\n{step}\n</step-{at}>\n"));
        self.done.push(format!(
            "\n<step-{at}-result>\n{text}\n</step-{at}-result>\n"
        ));
        self.ask(AGAIN)?;
        Ok(text)
    }

    /// What the model is asked for a summary, when the plan [is over](Self::is_over); `None` when there is nothing to sum
    /// up, or nobody could read it. OpenSearch asks for the latter all the same.
    #[must_use]
    pub fn summary(&self) -> Option<Params> {
        if self.done.is_empty() || self.interface == Some(Interface::OpenAi) {
            return None;
        }
        let mut params = self.params.clone();
        let question = &self.params["user_prompt"];
        let done = self.done.join("\n");
        let prompt = format!("Objective: {question}\n\nCompleted Steps:\n{done}");
        params.insert(PROMPT.to_owned(), prompt);
        let system = include_str!("plan/summary.txt");
        params.insert(SYSTEM.to_owned(), system.to_owned());
        Some(params)
    }

    /// The answer when the plan is over, with what the model said about the steps, if it did.
    #[must_use]
    pub fn gave_up(&self, summary: Option<&Map<String, Value>>) -> String {
        let start = format!("Max Steps Limit ({}) Reached.", self.most);
        let summary = summary.and_then(|answer| self.said(answer).ok());
        let summary = summary.map(|text| text.trim().to_owned());
        match (
            summary.filter(|text| !text.is_empty()),
            self.done.as_slice(),
        ) {
            (Some(summary), _) => {
                format!("{start} Here's a summary of the steps completed so far:\n\n{summary}")
            }
            (None, [.., step, result]) => format!(
                "{start} Use memory_id with same task to restart. \n Last executed step: {step}, \n Last executed step \
                 result: {result}"
            ),
            (None, _) => format!("{start} Use memory_id with same task to restart."),
        }
    }

    /// The parts of the answer: `ids` and those of the agent that did the steps, the `answer`, and the tokens when the
    /// request wants them.
    #[must_use]
    pub fn parts(&self, mut parts: Vec<Value>, answer: &str, usage: &Usage) -> Vec<Value> {
        for name in [MEMORY, MESSAGE] {
            parts.extend(self.params.get(name).map(|id| part(name, id)));
        }
        parts.push(json!({"name": RESPONSE, "dataAsMap": {RESPONSE: answer}}));
        let usage = usage
            .show()
            .filter(|_| is_on(&self.params, "include_token_usage"));
        parts.extend(usage);
        parts
    }
}

/// What a part of an answer says, with what tools brought for it.
fn brought(map: &Value) -> Option<String> {
    let map = map.as_object()?;
    let mut text = map.get(RESPONSE).map(written).unwrap_or_default();
    if let Some(info) = map.get("additional_info").and_then(Value::as_object) {
        text += "\n<step-traces>\n";
        for (name, value) in info {
            let value = match value {
                Value::Array(values) => {
                    let values: Vec<String> = values.iter().map(written).collect();
                    format!("[{}]", values.join(", "))
                }
                other => written(other),
            };
            text.extend(["<", name, ">\n", &value, "\n</", name, ">"]);
        }
        text += "\n</step-traces>\n";
    }
    Some(text)
}

#[cfg(test)]
mod tests;
