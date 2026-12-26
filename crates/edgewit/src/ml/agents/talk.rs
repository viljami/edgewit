//! What an agent keeps of a conversation: the question that it is asked, its steps, and its answer.

use edgewit_agents::{
    Params,
    fault::Fault,
    is_on,
    output::part,
    prompt::{QUESTION, Said},
};
use edgewit_ml::{Refusal, agent::Agent};
use edgewit_security::Subject;
use serde_json::{Map, Value};

use crate::{
    ml::{
        asked::{ADD, READ, allowed},
        memory::Memory,
    },
    node::Node,
};

/// The only kind of memory that agents have here.
const KIND: &str = "conversation_index";

const MEMORY: &str = "memory_id";
const MESSAGE: &str = "parent_interaction_id";
const AGAIN: &str = "regenerate_interaction_id";

/// How many messages an agent knows of a conversation, unless a request says so, and at most.
const KNOWN: u32 = 10;
const MOST_KNOWN: u32 = 10_000;

/// What a caller needs besides, to begin a conversation and to have an answer noted.
const BEGIN: &str = "cluster:admin/opensearch/ml/memory/conversation/create";
const CHANGE: &str = "cluster:admin/opensearch/ml/memory/interaction/update";

/// A conversation in which an agent answers.
#[derive(Debug)]
pub(super) struct Talk {
    memory: Memory,
    id: String,
    /// The message with the question.
    message: String,
    question: String,
    steps: u32,
    is_traced: bool,
    /// What was said before.
    pub said: Vec<Said>,
}

fn text(message: &Value, name: &str) -> String {
    message[name].as_str().unwrap_or_default().to_owned()
}

fn fields<const N: usize>(fields: [(&str, Value); N]) -> Map<String, Value> {
    fields
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

impl Talk {
    /// The conversation in which `agent` answers a request of `caller` with `params`, in which it is named afterwards;
    /// `None` for an agent without a memory.
    pub async fn open(
        node: &Node,
        caller: Option<&Subject>,
        agent: &Agent,
        params: &mut Params,
    ) -> Result<Option<Self>, Fault> {
        let Some(wanted) = &agent.memory else {
            return Ok(None);
        };
        if !wanted.kind.eq_ignore_ascii_case(KIND) {
            return Err(Refusal::bad("Wrong Memory type").into());
        }
        let (message, again) = (params.get(MESSAGE).cloned(), params.get(AGAIN).cloned());
        if message.is_some() && again.is_some() {
            return Err(Refusal::bad(
                "Provide either `parent_interaction_id` to update an existing interaction, or \
                 `regenerate_interaction_id` to create a new one.",
            )
            .into());
        }
        if again.is_some() && !params.contains_key(MEMORY) {
            return Err(Refusal::bad("A memory ID must be provided to regenerate.").into());
        }
        let known = params
            .get("message_history_limit")
            .map_or(Ok(KNOWN), |text| {
                let known = text
                    .trim()
                    .parse()
                    .ok()
                    .filter(|known| *known <= MOST_KNOWN);
                known.ok_or_else(|| {
                    Refusal::bad(format!(
                        "[message_history_limit] must be a number up to {MOST_KNOWN}"
                    ))
                })
            })?;
        for action in [READ, ADD, CHANGE] {
            allowed(caller, action).map_err(crate::error::OpenSearchError::from)?;
        }
        let memory = Memory::of(node, caller.map(|caller| caller.user.name.as_str()))?;
        let mut talk = Self {
            memory,
            id: String::new(),
            message: String::new(),
            question: params.get(QUESTION).cloned().unwrap_or_default(),
            steps: 0,
            is_traced: !is_on(params, "disable_trace"),
            said: Vec::new(),
        };
        if let Some(id) = params.get(MEMORY) {
            talk.id.clone_from(id);
            talk.memory.conversation(id).await?;
            talk.know(known).await?;
        } else {
            allowed(caller, BEGIN).map_err(crate::error::OpenSearchError::from)?;
            let mut named = fields([("name", talk.question.clone().into())]);
            if let Some(app) = &agent.app_type {
                named.insert("application_type".to_owned(), app.as_str().into());
            }
            talk.id = talk.memory.begin(named).await?;
        }
        talk.ask(
            message.filter(|_| params.contains_key(MEMORY)),
            again,
            params,
        )
        .await?;
        params.insert(MEMORY.to_owned(), talk.id.clone());
        params.insert(MESSAGE.to_owned(), talk.message.clone());
        Ok(Some(talk))
    }

    /// Reads the last `count` messages.
    async fn know(&mut self, count: u32) -> Result<(), Fault> {
        if count == 0 {
            return Ok(());
        }
        let before = self.memory.recent(&self.id, count).await?;
        let before = before.as_array().into_iter().flatten();
        self.said = before
            .map(|message| Said {
                question: text(message, "input"),
                answer: text(message, "response"),
            })
            .collect();
        Ok(())
    }

    /// Keeps the question, or takes the `message` that has it already. The message `again` is replaced, whose question it
    /// is unless `params` have another one.
    async fn ask(
        &mut self,
        message: Option<String>,
        again: Option<String>,
        params: &mut Params,
    ) -> Result<(), Fault> {
        if let Some(message) = message {
            self.memory.question(&self.id, &message).await?;
            self.message = message;
            return Ok(());
        }
        if let Some(again) = &again {
            let before = self.memory.question(&self.id, again).await?;
            if !params.contains_key(QUESTION) {
                self.question = before.unwrap_or_default();
                params.insert(QUESTION.to_owned(), self.question.clone());
            }
        }
        let question = self.question.as_str();
        let message = fields([("input", question.into()), ("response", "".into())]);
        self.message = self.memory.remember(&self.id, message).await?;
        if let Some(again) = &again {
            self.memory.unsay(again).await?;
        }
        Ok(())
    }

    /// The parts of an answer that say where it is kept; `message` is what the message is called.
    pub fn parts(&self, message: &str) -> Vec<Value> {
        vec![part(MEMORY, &self.id), part(message, &self.message)]
    }

    /// Where the answer will be.
    pub fn place(&self) -> Map<String, Value> {
        fields([
            (MEMORY, self.id.as_str().into()),
            (MESSAGE, self.message.as_str().into()),
        ])
    }

    /// Keeps what `who` answered to `asked` on the way.
    pub async fn step(&mut self, who: &str, asked: &str, answer: &str) -> Result<(), Fault> {
        if !self.is_traced {
            return Ok(());
        }
        self.steps += 1;
        let step = fields([
            ("input", asked.into()),
            ("response", answer.into()),
            ("origin", who.into()),
            ("parent_message_id", self.message.as_str().into()),
            ("trace_number", self.steps.into()),
        ]);
        self.memory.remember(&self.id, step).await?;
        Ok(())
    }

    /// Keeps the `answer`, if there is one, and what tools brought besides, if the agent tells.
    pub async fn end(
        &self,
        answer: Option<&str>,
        info: Option<&Map<String, Value>>,
    ) -> Result<(), Fault> {
        let parts = [
            ("additional_info", info.cloned().map(Value::from)),
            ("response", answer.map(Value::from)),
        ];
        let parts = parts
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value?)));
        Ok(self.memory.correct(&self.message, parts.collect()).await?)
    }

    /// Keeps why there is no answer.
    pub async fn fail(&self, why: &str) {
        let answer = format!("Agent execution failed: {why}");
        let part = fields([("response", answer.into())]);
        if let Err(err) = self.memory.correct(&self.message, part).await {
            tracing::warn!("the failure of an agent was not kept: {}", err.reason());
        }
    }
}
