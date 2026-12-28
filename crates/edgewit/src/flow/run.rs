//! Carries the steps of a workflow out, one after another.

use std::time::Duration;

use axum::http::StatusCode;
use edgewit_flow::{
    Refusal,
    act::{self, Act, Brings, different},
    check::Planned,
    inputs::{Outputs, Sources},
    state::Resource,
    workflow::{Texts, Workflow},
};
use serde_json::{Map, Value, json};
use tokio::time::{sleep, timeout};

use super::{Asker, store};
use crate::{sm_jobs::encode, state::AppState};

/// How long it rests between two looks at a task, at first and at most.
const FIRST_REST: Duration = Duration::from_millis(50);
const LAST_REST: Duration = Duration::from_secs(2);

/// A workflow that is being carried out.
pub(super) struct Run {
    pub state: AppState,
    pub api: Asker,
    pub id: String,
    pub workflow: Workflow,
    pub planned: Vec<Planned>,
    /// What the nodes brought that need nothing more.
    pub outputs: Outputs,
    pub params: Texts,
}

/// Why a step failed, and the exception that OpenSearch would have for it.
struct Fault {
    kind: &'static str,
    refusal: Refusal,
}

impl From<Refusal> for Fault {
    fn from(refusal: Refusal) -> Self {
        Self {
            kind: "WorkflowStepException",
            refusal,
        }
    }
}

/// The name that OpenSearch has for `status`, such as `NOT_FOUND`.
fn name_of(status: u16) -> String {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let name = status.canonical_reason().unwrap_or("Internal Server Error");
    name.to_uppercase().replace([' ', '-'], "_")
}

impl Run {
    /// Carries out all steps, up to the first that fails, and notes how it ended.
    pub async fn go(mut self) -> Result<(), Refusal> {
        let mut failed = None;
        for one in std::mem::take(&mut self.planned) {
            let done = timeout(one.timeout, self.step(&one)).await;
            let done = done.unwrap_or_else(|_| {
                let reason = format!("The step took longer than {:?}", one.timeout);
                Err(Fault {
                    kind: "OpenSearchTimeoutException",
                    refusal: Refusal::new(500, reason),
                })
            });
            let noted = match done {
                Ok((outputs, made)) => {
                    self.outputs.insert(one.node.id.clone(), outputs);
                    self.note(made).await.map_err(Fault::from)
                }
                Err(fault) => Err(fault),
            };
            if let Err(Fault { kind, refusal }) = noted {
                let reason = format!(
                    "{kind} during step {}, {}, restStatus: {}",
                    one.node.id,
                    refusal.reason,
                    name_of(refusal.status)
                );
                failed = Some(Refusal { reason, ..refusal });
                break;
            }
        }
        let (id, error) = (
            self.id.clone(),
            failed.as_ref().map(|failed| failed.reason.clone()),
        );
        let noted = store::change(&self.state, move |registry, now| {
            registry.end(&id, error, now);
            Ok(())
        });
        if let Err(refusal) = noted.await {
            tracing::warn!("the end of a workflow was not noted: {}", refusal.reason);
        }
        self.state.node.flows.running().remove(&self.id);
        failed.map_or(Ok(()), Err)
    }

    /// Notes what a step made.
    async fn note(&self, made: Vec<Resource>) -> Result<(), Refusal> {
        if made.is_empty() {
            return Ok(());
        }
        let id = self.id.clone();
        store::change(&self.state, move |registry, _| {
            registry.made(&id, made);
            Ok(())
        })
        .await
    }

    /// Carries one step out: its outputs, and what it made.
    async fn step(&self, one: &Planned) -> Result<(Map<String, Value>, Vec<Resource>), Fault> {
        let before = self.workflow.before(&one.node.id);
        let before: Outputs = before
            .filter_map(|id| Some((id.to_owned(), self.outputs.get(id)?.clone())))
            .collect();
        let sources = Sources {
            workflow: &self.id,
            node: &one.node,
            before: &before,
            shared: &self.workflow.user_params,
            params: &self.params,
        };
        let act = act::act(one.step, &sources).map_err(|refusal| Fault {
            kind: "FlowFrameworkException",
            refusal,
        })?;
        let deploys = matches!(&act, Act::Ask(request, _) if !request.query.is_empty())
            && one.step.name.starts_with("register_");
        let outputs = self.done(act).await?;
        let Some(kind) = one.step.makes else {
            return Ok((outputs, Vec::new()));
        };
        let resource = |step: &str| Resource {
            workflow_step_name: step.to_owned(),
            workflow_step_id: one.node.id.clone(),
            resource_type: kind.to_owned(),
            resource_id: outputs[kind].as_str().unwrap_or_default().to_owned(),
        };
        let mut made = vec![resource(one.step.name)];
        if deploys {
            made.push(resource("deploy_model"));
        }
        Ok((outputs, made))
    }

    /// Does what a step asks for, and gives its outputs.
    async fn done(&self, act: Act) -> Result<Map<String, Value>, Refusal> {
        let (request, brings) = match act {
            Act::Rest(length, outputs) => {
                sleep(length).await;
                return Ok(outputs);
            }
            Act::Settings(index, wanted) => {
                let path = format!("/{}/_settings", encode(&index));
                let asked = format!("{path}?flat_settings=true&include_defaults=true");
                let current = self.api.send("GET", &asked, None).await?;
                let kept = current.get(&index).unwrap_or(&Value::Null);
                let mut settings = kept["defaults"].as_object().cloned().unwrap_or_default();
                settings.extend(kept["settings"].as_object().cloned().unwrap_or_default());
                let changed = different(&index, wanted, &settings.into())?;
                self.api.send("PUT", &path, Some(&changed.into())).await?;
                return Ok(Map::from_iter([("index_name".to_owned(), index.into())]));
            }
            Act::Ask(request, brings) => (request, brings),
        };
        let answer = match self.api.ask(&request).await {
            // What is to be deleted is gone.
            Err(refusal) if refusal.status == 404 && request.method == "DELETE" => json!({}),
            answer => answer?,
        };
        if let Some(failures) = answer["failures"]
            .as_array()
            .filter(|list| !list.is_empty())
        {
            let reason = format!("Failed to get bulk response {}", json!(failures));
            return Err(Refusal::bad(reason));
        }
        match brings {
            Brings::Outputs(outputs) => Ok(outputs),
            Brings::Id(name, status) => {
                let mut outputs = Map::from_iter([(name.to_owned(), answer[name].clone())]);
                if let Some(status) = status {
                    outputs.insert(status.to_owned(), answer["status"].clone());
                }
                Ok(outputs)
            }
            Brings::Task => {
                let what = if request.path.last().is_some_and(|part| part == "_deploy") {
                    "Deploy model"
                } else {
                    "Local model registration"
                };
                self.task(answer["task_id"].as_str().unwrap_or_default(), what)
                    .await
            }
        }
    }

    /// Waits until the task `id` ends, which does `what`, and gives the id of its model.
    async fn task(&self, id: &str, what: &str) -> Result<Map<String, Value>, Refusal> {
        let path = format!("/_plugins/_ml/tasks/{}", encode(id));
        let mut rest = FIRST_REST;
        loop {
            let task = self.api.send("GET", &path, None).await?;
            let state = task["state"].as_str().unwrap_or_default();
            match state {
                "COMPLETED" => {
                    return Ok(Map::from_iter([
                        ("model_id".to_owned(), task["model_id"].clone()),
                        ("register_model_status".to_owned(), state.into()),
                    ]));
                }
                "FAILED" => {
                    let error = task["error"].as_str().unwrap_or_default();
                    let reason = format!("{what} failed with error : {error}");
                    return Err(Refusal::bad(reason));
                }
                _ => {}
            }
            sleep(rest).await;
            rest = (rest * 2).min(LAST_REST);
        }
    }
}

#[cfg(test)]
mod tests;
