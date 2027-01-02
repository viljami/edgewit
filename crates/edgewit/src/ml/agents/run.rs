//! A run of an agent.

use std::sync::Arc;

use axum::{
    Router,
    http::{Extensions, Method},
};
use edgewit_agents::{
    Params, call,
    catalog::{self, Offer},
    chat::{Chat, Next},
    fault::Fault,
    notes::NOTES,
    prompt::{QUESTION, transcript},
    usage::{Model, Usage},
};
use edgewit_core::{aggs::zone::Zone, java_time::Pattern};
use edgewit_ml::{
    Refusal,
    agent::{Agent, Kind, Llm, Tool},
    registry::{Called, Registry},
    template::quoted,
};
use edgewit_security::Subject;
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};

use super::{planner::OF_AGENT, talk::Talk};
use crate::{
    error::OpenSearchError,
    internal,
    ml::{
        asked::allowed,
        limits::Asking,
        store,
        stream::{self, Listener},
    },
    node::Node,
    security::audit::now_millis,
    sm_jobs::encode,
    state::AppState,
};

/// How deep agents may run other agents.
const MOST_DEPTH: u32 = 8;

const DATE: &str = "yyyy-MM-dd'T'HH:mm:ss'Z'";

/// What the steps of the model are kept as.
const LLM: &str = "LLM";

/// What a caller needs to have a model of an agent called that answers bit by bit.
const STREAM: &str = "cluster:admin/opensearch/ml/predict/stream";

/// Runs agents for one caller.
#[derive(Clone)]
pub(super) struct Run {
    pub node: Arc<Node>,
    pub caller: Option<Arc<Subject>>,
    pub registry: Arc<Registry>,
    api: Router,
    extensions: Extensions,
}

/// An agent that was asked something.
#[derive(Debug)]
pub(super) struct Asked {
    pub agent: Agent,
    pub params: Params,
    pub talk: Option<Talk>,
    pub depth: u32,
    /// Who hears the answer as it is written, if anybody does.
    pub listener: Option<Listener>,
}

impl Asked {
    /// Where the answer will be, for an agent with a memory.
    pub fn place(&self) -> Option<Map<String, Value>> {
        self.talk.as_ref().map(Talk::place)
    }
}

/// The time now, as the Java `pattern` has it.
pub(super) fn time(pattern: Option<&str>) -> String {
    let asked = pattern.filter(|pattern| !pattern.trim().is_empty());
    let pattern = asked.and_then(Pattern::new).or_else(|| Pattern::new(DATE));
    pattern
        .map(|pattern| pattern.format(now_millis(), &Zone::UTC))
        .unwrap_or_default()
}

impl Run {
    pub async fn new(state: &AppState, caller: Option<Arc<Subject>>) -> Result<Self, Fault> {
        let registry = Arc::new(store::read(state).await?);
        Self::of(Arc::clone(&state.node), registry, caller)
    }

    /// Runs the agents of `registry` on `node` for `caller`.
    pub fn of(
        node: Arc<Node>,
        registry: Arc<Registry>,
        caller: Option<Arc<Subject>>,
    ) -> Result<Self, Fault> {
        let (api, extensions) = internal::as_subject(&node, &node.api.get()?, caller.as_ref())?;
        Ok(Self {
            node,
            caller,
            registry,
            api,
            extensions,
        })
    }

    /// Asks the API of the node, with the rights of the caller.
    pub async fn ask(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Fault> {
        let (api, extensions) = (self.api.clone(), self.extensions.clone());
        let asked = internal::answer_with(api, method, path, body, extensions);
        let (status, answer) = asked.await?;
        if status.is_success() {
            return Ok(answer);
        }
        let error = &answer["error"];
        let text = |name: &str, otherwise: &str| {
            let text = error[name].as_str().unwrap_or(otherwise);
            text.to_owned()
        };
        Err(Fault {
            status: status.as_u16(),
            kind: text("type", "status_exception"),
            reason: text("reason", status.canonical_reason().unwrap_or_default()),
        })
    }

    /// The first part of what the model `id` answers to `params`.
    pub async fn model(&self, id: &str, params: &Params) -> Result<Map<String, Value>, Fault> {
        let path = format!("/_plugins/_ml/models/{}/_predict", encode(id));
        let body = json!({"parameters": params});
        let mut answer = self.ask(Method::POST, &path, Some(&body)).await?;
        let first = answer.pointer_mut("/inference_results/0/output/0");
        let mut first = first.map_or(Value::Null, Value::take);
        match (first["dataAsMap"].take(), first["result"].take()) {
            (Value::Object(map), _) => Ok(map),
            (_, Value::Null) => Err(Refusal {
                kind: "illegal_state_exception",
                ..Refusal::status(500, "LLM returns wrong or empty tensors")
            }
            .into()),
            (_, text) => Ok(Map::from_iter([("response".to_owned(), text)])),
        }
    }

    /// What the model `id` answers to `params`, which `listener` hears as it comes.
    async fn said(
        &self,
        id: &str,
        params: &Params,
        listener: &Listener,
    ) -> Result<Map<String, Value>, Fault> {
        let caller = self.caller.as_deref();
        allowed(caller, STREAM).map_err(OpenSearchError::from)?;
        let call = Asking {
            registry: &self.registry,
            model: id,
            user: caller.map(|caller| caller.user.name.as_str()),
        };
        let body = json!({"parameters": params});
        let (answer, _) = stream::ask(&self.node, call, &body, listener).await?;
        Ok(answer)
    }

    /// Asks the agent `id`, `depth` agents deep.
    pub async fn begin(&self, id: &str, mut params: Params, depth: u32) -> Result<Asked, Fault> {
        if depth > MOST_DEPTH {
            let reason = format!("agents run each other more than {MOST_DEPTH} deep");
            return Err(Refusal::bad(reason).into());
        }
        let agent = self.registry.agent(id)?.clone();
        let talk = Talk::open(&self.node, self.caller.as_deref(), &agent, &mut params).await?;
        Ok(Asked {
            agent,
            params,
            talk,
            depth,
            listener: None,
        })
    }

    /// The parts of the answer to `asked`.
    pub async fn finish(&self, mut asked: Asked) -> Result<Vec<Value>, Fault> {
        let done = match asked.agent.kind()? {
            Kind::Conversational => self.converse(&mut asked).await,
            Kind::Planning => self.plan(&mut asked).await,
            kind => self.follow(&mut asked, kind).await,
        };
        if let (Err(fault), Some(talk)) = (&done, &asked.talk) {
            talk.fail(&fault.reason).await;
        }
        done
    }

    /// The parts of what the agent `id` answers to another one.
    pub fn within(
        &self,
        id: String,
        params: Params,
        depth: u32,
    ) -> BoxFuture<'_, Result<Vec<Value>, Fault>> {
        Box::pin(async move {
            let asked = self.begin(&id, params, depth).await?;
            self.finish(asked).await
        })
    }

    /// Runs the tools one after another. Each has what those before it brought.
    async fn follow(&self, asked: &mut Asked, kind: Kind) -> Result<Vec<Value>, Fault> {
        let Asked {
            agent,
            params,
            talk,
            depth,
            ..
        } = asked;
        let tools: Vec<Tool> = call::selected(agent.tools(), params)
            .into_iter()
            .cloned()
            .collect();
        let Some(last) = tools.len().checked_sub(1) else {
            return Err(Refusal::bad("no tool configured").into());
        };
        // Only these agents answer in their conversation.
        let is_told = kind == Kind::ConversationalFlow && agent.app_type.is_some();
        let mut parts = Vec::new();
        if let Some(talk) = talk.as_ref().filter(|_| is_told) {
            parts = talk.parts("parent_message_id");
            let before = transcript(&talk.said);
            if !before.is_empty() {
                let before = format!(
                    "Below is Chat History between Human and AI which sorted by time with asc order:\n{before}"
                );
                params.insert("chat_history".to_owned(), before);
            }
        }
        let question = params.get(QUESTION).cloned().unwrap_or_default();
        let mut info = Map::new();
        let mut answer = String::new();
        for (at, tool) in tools.iter().enumerate() {
            let made = call::of_request(tool, params);
            let mut given = made.clone();
            let output = self.tool(tool, &made, &mut given, *depth).await?;
            if kind == Kind::Flow && last == 0 {
                return Ok(output.alone());
            }
            let name = tool.name();
            let long = format!("{name}.output");
            answer = output.clone().filtered(&made).text();
            params.insert(long.clone(), quoted(&answer));
            if at == last || tool.include_output_in_agent_response {
                parts.extend(output.named(name, &made));
                if !is_told {
                    info.insert(long, answer.as_str().into());
                }
            }
            if let Some(talk) = talk.as_mut().filter(|_| is_told) {
                talk.step(name, &question, &answer).await?;
            }
        }
        if let Some(talk) = talk {
            talk.end(is_told.then_some(answer.as_str()), Some(&info))
                .await?;
        }
        Ok(parts)
    }

    /// The model as the counts of its tokens name it.
    pub(super) fn counted(&self, id: &str) -> Usage {
        let model = self.registry.model(id).ok();
        let connector = match self.registry.called(id, true) {
            Ok(Called::Connector(connector)) => connector.predict().ok(),
            _ => None,
        };
        Usage::of(Model {
            id: id.to_owned(),
            name: model.map_or(id, |model| &model.name).to_owned(),
            url: connector.map_or(id, |action| &action.url).to_owned(),
        })
    }

    /// The tools of `agent` that `params` select, and what a model is told about them.
    pub(super) fn offers<'a>(
        agent: &'a Agent,
        params: &Params,
    ) -> Result<(Vec<&'a Tool>, Vec<Offer>), Refusal> {
        let tools = call::selected(agent.tools(), params);
        let offers = tools.iter().map(|tool| {
            let entry = catalog::find(&tool.kind);
            let entry = entry.ok_or_else(|| Refusal::bad("Tool type not found"))?;
            Ok(Offer::new(tool, entry, params))
        });
        let offers = offers.collect::<Result<_, Refusal>>()?;
        Ok((tools, offers))
    }

    /// Lets the model choose among the tools until it answers.
    async fn converse(&self, asked: &mut Asked) -> Result<Vec<Value>, Fault> {
        let Asked {
            agent,
            params,
            talk,
            depth,
            listener,
        } = asked;
        let llm = agent.llm()?;
        let mut all = agent.parameters.clone().unwrap_or_default();
        all.extend(params.clone());
        let question = all.get(QUESTION).cloned();
        let question = question.ok_or_else(|| Refusal::bad("[question] is missing"))?;
        let (tools, offers) = Self::offers(agent, &all)?;
        let said = talk.as_ref().map(|talk| talk.said.as_slice());
        let mut chat = Chat::new(llm, (all, said.unwrap_or_default()), &offers, &time)?;
        let mut usage = self.counted(&llm.model_id);
        let mut ids = Vec::new();
        if let Some(talk) = &talk {
            ids = talk.parts("parent_interaction_id");
        }
        let listener = listener.as_ref();
        if let Some(listener) = listener {
            listener.begin_with(ids.clone());
        }
        let answer = loop {
            let heard = match listener {
                Some(listener) => self.said(&llm.model_id, chat.params(), listener).await?,
                None => self.model(&llm.model_id, chat.params()).await?,
            };
            usage.add(chat.interface(), &heard);
            let next = chat.hear(&heard)?;
            let (name, input) = match next {
                Next::Answer(answer) => break answer,
                Next::GiveUp => break self.sum_up(llm, &chat, (&mut usage, listener)).await?,
                Next::Use { tool, input } => (tool, input),
            };
            if let Some(talk) = talk {
                talk.step(LLM, &question, chat.last()).await?;
            }
            let Some(tool) = tools.iter().find(|tool| tool.name() == name) else {
                return Err(Refusal::bad(format!("Tool not found: {name}")).into());
            };
            let mut made = call::of_request(tool, chat.params());
            let model = || llm.model_id.clone();
            made.entry(OF_AGENT.to_owned()).or_insert_with(model);
            let mut given = if tool.kind == "MLModelTool" {
                call::of_question(tool, chat.params(), &input)
            } else {
                call::of_model(tool, chat.params(), &input)?
            };
            let output = self.tool(tool, &made, &mut given, *depth).await;
            if let Some(notes) = given.remove(NOTES) {
                chat.set(NOTES, notes);
            }
            let output = output.map(|output| output.filtered(&made));
            let output = output.map_err(|fault| fault.reason);
            let goes_on = chat.learn(output, tool.include_output_in_agent_response)?;
            if let Some(listener) = listener {
                listener.say(chat.last(), false).await?;
            }
            if let Some(talk) = talk {
                talk.step(&name, &input, chat.last()).await?;
            }
            if !goes_on {
                break self.sum_up(llm, &chat, (&mut usage, listener)).await?;
            }
        };
        if let Some(talk) = talk {
            talk.step(LLM, &question, &answer).await?;
            talk.end(Some(&answer), Some(chat.info())).await?;
        }
        if let (Some(listener), Some(usage)) = (listener, chat.usage(&usage)) {
            listener.show(vec![usage]).await?;
        }
        Ok(chat.parts(ids, &answer, &usage))
    }

    /// The answer of an agent that took too many turns: what the model says about them.
    async fn sum_up(
        &self,
        llm: &Llm,
        chat: &Chat,
        (usage, listener): (&mut Usage, Option<&Listener>),
    ) -> Result<String, Fault> {
        let summary = match chat.summary() {
            Some(params) => self.model(&llm.model_id, &params).await.ok(),
            None => None,
        };
        if let Some(summary) = &summary {
            usage.add(chat.interface(), summary);
        }
        let answer = chat.gave_up(summary.as_ref());
        if let Some(listener) = listener {
            listener.say(&answer, false).await?;
        }
        Ok(answer)
    }
}
