//! The turns of a model that uses tools until it can answer. Whoever has a [`Chat`] asks the model with
//! [`Chat::params`], says what it answered ([`Chat::hear`]) and what the tool brought that it wants ([`Chat::learn`]).

use edgewit_ml::{Refusal, agent::Llm};
use serde_json::{Map, Value, json};

use crate::{
    Params,
    catalog::Offer,
    interface::{self, Interface, TEXT, replaced},
    is_on,
    output::{Output, part},
    prompt::{self, PROMPT, Said, TOOL_RESPONSE},
    reply::{self, Call},
    usage::Usage,
};

/// The parameter with the most turns: one is an answer of the model or a run of a tool.
const MOST: &str = "max_iteration";
const DEFAULT_MOST: u32 = 10;

/// Parameters that change what an agent does, which Edgewit does not follow.
const UNSUPPORTED: [&str; 3] = [
    "llm_response_exclude_path",
    "memory_configuration",
    "mcp_connectors",
];

const INTERACTIONS: &str = "_interactions";
const SCRATCHPAD: &str = "scratchpad";

/// What comes next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// The agent has its answer.
    Answer(String),
    /// The tool of this name is to run with this input.
    Use { tool: String, input: String },
    /// There were too many turns.
    GiveUp,
}

/// A conversation of a model and the tools of an agent.
#[derive(Debug)]
pub struct Chat {
    params: Params,
    interface: Option<Interface>,
    /// The prompt, without what the tools brought.
    template: String,
    tools: Vec<String>,
    /// What the tools brought, for the prompt and for models with an interface.
    scratchpad: String,
    messages: Vec<String>,
    /// How many turns there were, and may be.
    turns: u32,
    most: u32,
    call: Call,
    thought: String,
    /// What was said in each turn.
    steps: Vec<String>,
    /// What those tools brought whose output belongs to the answer.
    info: Map<String, Value>,
}

impl Chat {
    /// Begins one with `llm` and the tools `offers`, for a request with `params` after what was `said` before. `now` writes
    /// the time with a pattern.
    ///
    /// # Errors
    ///
    /// A parameter cannot be used.
    pub fn new(
        llm: &Llm,
        (mut params, said): (Params, &[Said]),
        offers: &[Offer],
        now: &dyn Fn(Option<&str>) -> String,
    ) -> Result<Self, Refusal> {
        let interface = Interface::of(&params)?;
        if let Some(interface) = interface {
            interface.configure(&mut params);
        }
        prompt::remember(&mut params, said);
        let mut params = prompt::parameters(llm, params, now);
        if let Some(name) = UNSUPPORTED.iter().find(|name| params.contains_key(**name)) {
            return Err(Refusal::bad(format!(
                "[{name}] is not supported by Edgewit"
            )));
        }
        let most = params.get(MOST).map_or(Ok(DEFAULT_MOST), |most| {
            let most = most.trim().parse().ok().filter(|most| *most > 0);
            most.ok_or_else(|| Refusal::bad(format!("[{MOST}] must be a positive number")))
        })?;
        let template = prompt::compose(&mut params, offers)?;
        let mut chat = Self {
            interface,
            params,
            template,
            tools: offers.iter().map(|offer| offer.name.clone()).collect(),
            scratchpad: String::new(),
            messages: Vec::new(),
            turns: 0,
            most,
            call: Call::default(),
            thought: String::new(),
            steps: Vec::new(),
            info: Map::new(),
        };
        chat.write();
        Ok(chat)
    }

    /// What the model is asked with now.
    #[must_use]
    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Sets a parameter that tools and later questions have too.
    pub fn set(&mut self, name: &str, value: String) {
        self.params.insert(name.to_owned(), value);
    }

    #[must_use]
    pub fn interface(&self) -> Option<Interface> {
        self.interface
    }

    /// What the model said or a tool brought last.
    #[must_use]
    pub fn last(&self) -> &str {
        self.steps.last().map(String::as_str).unwrap_or_default()
    }

    /// Puts what there is by now into the parameters.
    fn write(&mut self) {
        let values = [(SCRATCHPAD.to_owned(), self.scratchpad.clone())];
        let prompt = replaced(&self.template, "${parameters.", &values);
        self.params.insert(PROMPT.to_owned(), prompt);
        if !self.messages.is_empty() {
            let messages = format!(", {}", self.messages.join(", "));
            self.params.insert(INTERACTIONS.to_owned(), messages);
        }
    }

    /// The tool that a model means with `name`: it may write more than the name.
    fn meant(&self, name: &str) -> Option<&String> {
        let lower = name.to_lowercase();
        let exact = self.tools.iter().find(|tool| *tool == name);
        let within = || {
            let mut tools = self.tools.iter();
            tools.find(|tool| lower.contains(&tool.to_lowercase()))
        };
        exact.or_else(within)
    }

    /// Takes the model's `answer`.
    ///
    /// # Errors
    ///
    /// It cannot be read.
    pub fn hear(&mut self, answer: &Map<String, Value>) -> Result<Next, Refusal> {
        let reply = reply::read(&self.params, answer)?;
        self.turns += 1;
        let call = reply.call.filter(|_| reply.answer.is_none());
        let tool = call
            .as_ref()
            .and_then(|call| self.meant(&call.tool))
            .cloned();
        let (Some(mut call), Some(tool)) = (call, tool) else {
            let answer = reply.answer.unwrap_or(reply.said);
            return Ok(Next::Answer(answer.trim().to_owned()));
        };
        self.thought = reply.thought;
        self.steps.push(reply.said);
        self.messages.extend(call.message.take());
        let input = call.input.clone();
        call.tool.clone_from(&tool);
        self.call = call;
        if self.turns >= self.most {
            self.write();
            return Ok(Next::GiveUp);
        }
        Ok(Next::Use { tool, input })
    }

    /// Takes what the tool brought, or why it failed; `is_shown` when it belongs to the answer. Whether the model may be
    /// asked again.
    ///
    /// # Errors
    ///
    /// A template leads back to itself.
    pub fn learn(
        &mut self,
        outcome: Result<Output, String>,
        is_shown: bool,
    ) -> Result<bool, Refusal> {
        self.turns += 1;
        let tool = &self.call.tool;
        let (text, told) = match outcome {
            Ok(output) if self.interface.is_some() => (output.text(), output.text()),
            Ok(output) => (output.short(), output.short()),
            Err(why) => (
                format!("Failed to run the tool {tool} with the error message {why}."),
                format!("Tool {tool} failed: {why}"),
            ),
        };
        if is_shown {
            let kept = self.info.entry(format!("{tool}.output"));
            if let Value::Array(kept) = kept.or_insert_with(|| json!([])) {
                kept.push(text.clone().into());
            }
        }
        let values = [
            ("llm_tool_selection_response", self.last().to_owned()),
            ("tool_name", tool.clone()),
            ("tool_input", self.call.input.clone()),
            ("observation", text.clone()),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        let template = self.params.get(TOOL_RESPONSE);
        let template = template.map(String::as_str).unwrap_or_default();
        self.scratchpad += &replaced(template, "${parameters.", &values);
        self.scratchpad += "\n\n";
        let message = interface::outcome(&self.params, &self.call.id, &told)?;
        self.messages.extend(message);
        self.steps.push(text);
        self.write();
        Ok(self.turns < self.most)
    }

    /// What the model is asked for a summary of the steps, when it gave up; `None` when nobody could read it. OpenSearch
    /// asks for it all the same.
    #[must_use]
    pub fn summary(&self) -> Option<Params> {
        let is_read = !matches!(self.interface, Some(Interface::OpenAi | Interface::Gemini));
        is_read.then(|| prompt::summary(&self.params, &self.steps))
    }

    /// The answer when it gave up, with what the model said about the steps, if it did.
    #[must_use]
    pub fn gave_up(&self, summary: Option<&Map<String, Value>>) -> String {
        let text = |value: &Value| {
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            Some(text.trim().to_owned()).filter(|text| !text.is_empty())
        };
        let read = |answer: &Map<String, Value>| match answer.get("response") {
            Some(said) => text(said),
            None => text(&reply::found(&self.params, TEXT, &answer.clone().into(), None).ok()??),
        };
        let most = self.most;
        let start =
            format!("Agent reached maximum iterations ({most}) without completing the task");
        match summary.and_then(read) {
            Some(summary) => {
                format!("{start}. Here's a summary of the steps completed so far:\n\n{summary}")
            }
            None if self.thought.is_empty() => start,
            None => format!("{start}. Last thought: {}", self.thought),
        }
    }

    /// What tools brought that belongs to the answer.
    #[must_use]
    pub fn info(&self) -> &Map<String, Value> {
        &self.info
    }

    /// The part of the answer with the tokens that it took, when the request wants it.
    #[must_use]
    pub fn usage(&self, usage: &Usage) -> Option<Value> {
        let is_wanted = is_on(&self.params, "include_token_usage");
        usage.show().filter(|_| is_wanted)
    }

    /// The parts of the agent's answer: `ids`, then the `answer`, or also every step when the request wants them.
    #[must_use]
    pub fn parts(&self, ids: Vec<Value>, answer: &str, usage: &Usage) -> Vec<Value> {
        let mut parts = ids;
        if is_on(&self.params, "verbose") {
            parts.extend(self.steps.iter().map(|step| part("response", step)));
            parts.push(part("response", answer));
        } else {
            let map = json!({"response": answer, "additional_info": self.info});
            parts.push(json!({"name": "response", "dataAsMap": map}));
        }
        parts.extend(self.usage(usage));
        parts
    }
}

#[cfg(test)]
mod tests;
