//! The agents, and the tasks of those that run while nobody waits (ADR 0351).

use serde_json::{Map, Value, json};

use super::{AGENTS, At, Registry, check_room, id_for, tasks::AGENT};
use crate::{
    Refusal,
    agent::{Agent, EXECUTOR},
    fields::{object, text},
};

/// The most bytes of an answer that a task keeps: every call reads all tasks.
const MAX_ANSWER: usize = 256 * 1024;

fn no_agent(id: &str) -> Refusal {
    Refusal::status(
        404,
        format!("Failed to find agent with the provided agent id: {id}"),
    )
}

impl Registry {
    /// Keeps the agent that `body` describes, and one that does its steps when it plans and names none.
    ///
    /// # Errors
    ///
    /// It cannot be used, or its id is taken.
    pub fn create_agent(&mut self, body: &Value, at: At) -> Result<Value, Refusal> {
        let mut agent = Agent::read(body, at.now)?;
        check_room(&self.agents, "agents")?;
        let wanted = text(object(body, "agent")?, "agent_id")?;
        let id = id_for("agent", wanted, &self.agents, at.new_id)?;
        if let Some(executor) = agent.executor() {
            let does = (at.new_id)()?;
            let parameters = agent.parameters.get_or_insert_default();
            parameters.insert(EXECUTOR.to_owned(), does.clone());
            self.agents.put(&does, executor);
        }
        self.agents.put(&id, agent);
        Ok(json!({"agent_id": id}))
    }

    /// The agent `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn agent(&self, id: &str) -> Result<&Agent, Refusal> {
        self.agents.get(id).ok_or_else(|| no_agent(id))
    }

    /// Changes the agent `id`.
    ///
    /// # Errors
    ///
    /// It is not there, or could not be used as it would be then.
    pub fn update_agent(&mut self, id: &str, body: &Value, at: At) -> Result<Value, Refusal> {
        let gone = || Refusal::status(404, format!("Failed to get agent with ID {id}"));
        let mut agent = self.agents.get(id).ok_or_else(gone)?.clone();
        agent.update(body, at.now)?;
        Ok(self.agents.update(AGENTS, id, agent))
    }

    /// Removes the agent `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn delete_agent(&mut self, id: &str) -> Result<Value, Refusal> {
        if self.agents.get(id).is_none() {
            return Err(Refusal::status(404, "Fail to find ml agent"));
        }
        Ok(self.agents.remove(AGENTS, id))
    }

    /// Begins to run an agent, whose answer so far is `response`, and gives the id of the task.
    ///
    /// # Errors
    ///
    /// There is no new id.
    pub fn begin_agent(&mut self, response: Map<String, Value>, at: At) -> Result<String, Refusal> {
        let id = self.begin(AGENT, "AGENT", None, at)?;
        self.answer(&id, response);
        Ok(id)
    }

    /// Notes what the agent of `task` answered, or why it failed.
    pub fn end_agent(&mut self, task: &str, done: Result<Map<String, Value>, String>, at: At) {
        let is_long = |answer: &Map<String, Value>| {
            Value::from(answer.clone()).to_string().len() > MAX_ANSWER
        };
        let done = done.and_then(|answer| {
            if is_long(&answer) {
                return Err(format!(
                    "the answer has more than {MAX_ANSWER} bytes, which is more than a task keeps"
                ));
            }
            Ok(answer)
        });
        match done {
            Ok(answer) => {
                self.answer(task, answer);
                self.end(task, None, None, at.now);
            }
            Err(why) => self.end(task, None, Some(why), at.now),
        }
    }

    /// Adds the parts of `answer` to the response of `task`.
    fn answer(&mut self, task: &str, answer: Map<String, Value>) {
        let Some(mut kept) = self.tasks.get(task).cloned() else {
            return;
        };
        kept.response.get_or_insert_with(Map::new).extend(answer);
        self.tasks.put(task, kept);
    }
}

#[cfg(test)]
mod tests;
