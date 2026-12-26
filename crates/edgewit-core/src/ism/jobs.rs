//! The actions `rollup` and `transform` of a policy (ADR 0305): make a job that runs once over the managed index, then
//! wait on later runs until it has finished, with the index-management plugin's step names and messages.

use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};

use super::{
    calls::{AsUser, Refused},
    managed::{Managed, Step},
    run::{count_failure, message},
};
use crate::{
    mustache::{Escape, Limits, Template},
    snapshot::blobs::hex,
};

/// A kind of job.
pub(super) struct Kind {
    name: &'static str,
    /// `name` as sentences start with it.
    title: &'static str,
    /// Where the API has its jobs.
    path: &'static str,
    /// The step that makes the job.
    pub(super) attempt: &'static str,
    /// The step that waits for it to finish.
    wait: &'static str,
    /// Where `_explain` has how far the job is.
    metadata: &'static str,
}

pub(super) const ROLLUP: Kind = Kind {
    name: "rollup",
    title: "Rollup",
    path: "/_plugins/_rollup/jobs",
    attempt: "attempt_create_rollup",
    wait: "wait_for_rollup_completion",
    metadata: "rollup_metadata",
};

pub(super) const TRANSFORM: Kind = Kind {
    name: "transform",
    title: "Transform",
    path: "/_plugins/_transform",
    attempt: "attempt_create_transform",
    wait: "wait_for_transform_completion",
    metadata: "transform_metadata",
};

/// How a step ended: its status and its info.
type Ended = (&'static str, Map<String, Value>);

fn failed(text: &str, cause: &str) -> Ended {
    let mut info = message(text);
    info.insert("cause".to_owned(), json!(cause));
    ("failed", info)
}

/// Runs the next step of the action that makes a job of `kind` as `body` says, for the index `name`. A failed step is
/// tried again on the next runs, up to `retries` times.
pub(super) fn run(
    (kind, body): (&Kind, &Value),
    name: &str,
    managed: &mut Managed,
    retries: u64,
    now_ms: i64,
    api: &AsUser<'_>,
) {
    let waits = managed.step.as_ref().is_some_and(|step| {
        (step.name == kind.wait && step.status != "failed")
            || (step.name == kind.attempt && step.status == "completed")
    });
    let (step, (status, info)) = if waits {
        (kind.wait, kind.wait(name, managed, api))
    } else {
        (kind.attempt, kind.attempt(name, body, managed, now_ms, api))
    };
    managed.job_kind = Some(kind.name.to_owned());
    managed.step = Some(Step {
        name: step.to_owned(),
        start_time: now_ms,
        status: status.to_owned(),
    });
    managed.info = info;
    if status == "failed" {
        count_failure(managed, retries);
    }
}

impl Kind {
    /// Makes the job. One of the same id was made for the same index and action before: a rollup stays as it is, unless
    /// it failed for this action, and a transform runs again.
    fn attempt(
        &self,
        index: &str,
        body: &Value,
        managed: &mut Managed,
        now_ms: i64,
        api: &AsUser<'_>,
    ) -> Ended {
        let job = match self.job(index, body) {
            Ok(job) => job,
            Err(cause) => {
                return failed("Failed to validate resolved indices for rollup job", &cause);
            }
        };
        let id = hex(&Sha1::digest(format!("{index} {body}")));
        let has_failed = managed.failed_job.as_ref() == Some(&id);
        let mut request = job;
        request["schedule"] =
            json!({"interval": {"start_time": now_ms, "period": 1, "unit": "Minutes"}});
        request["enabled"] = json!(true);
        request["continuous"] = json!(false);
        let path = format!("{}/{id}", self.path);
        let about = format!("the {} job [{id}] [index={index}]", self.name);
        let made = api.call("PUT", &path, Some(&json!({self.name: request})));
        managed.job_id = Some(id.clone());
        let done = |text: String| ("completed", message(&text));
        match made {
            Ok(_) => done(format!("Successfully created {about}")),
            Err(Refused { status: 409, .. }) if self.name == ROLLUP.name && !has_failed => {
                let mut info = Map::new();
                let text =
                    format!("Rollup job [{id}] already exists, skipping creation [index={index}]");
                info.insert("info".to_owned(), json!(text));
                ("completed", info)
            }
            Err(Refused { status: 409, .. }) => {
                match api.call("POST", &format!("{path}/_start"), None) {
                    Ok(_) => {
                        managed.failed_job = None;
                        done(format!("Successfully restarted {about}"))
                    }
                    Err(refused) => failed(&format!("Failed to start {about}"), &refused.reason),
                }
            }
            Err(refused) => failed(&format!("Failed to create {about}"), &refused.reason),
        }
    }

    /// The job for `index`: only a rollup may name another source, and has templates in its names.
    fn job(&self, index: &str, body: &Value) -> Result<Value, String> {
        let mut job = body.clone();
        if self.name != ROLLUP.name {
            job["source_index"] = json!(index);
            return Ok(job);
        }
        let given = |key: &str| body[key].as_str();
        let (source, target) = (
            given("source_index").unwrap_or(index),
            given("target_index").unwrap_or_default(),
        );
        if source == target {
            return Err("Your source and target index cannot be the same".to_owned());
        }
        let model = json!({"ctx": {"index": index, "source_index": source}});
        let resolved = |key: &str, name: &str| {
            let rendered = Template::parse(name, Escape::Json)
                .and_then(|template| template.render(&model, Limits::SEARCH))
                .map_err(|why| why.reason)?;
            if rendered.is_empty() {
                return Err(format!("Resolved {key} cannot be empty"));
            }
            Ok(rendered)
        };
        let source = resolved("source_index", source)?;
        let target = resolved("target_index", target)?;
        if source == target {
            return Err(format!(
                "Source and target indices must be different: {source}"
            ));
        }
        job["source_index"] = json!(source);
        job["target_index"] = json!(target);
        Ok(job)
    }

    /// Asks how far the job is.
    fn wait(&self, index: &str, managed: &mut Managed, api: &AsUser<'_>) -> Ended {
        let (name, title) = (self.name, self.title);
        let Some(id) = managed.job_id.clone() else {
            let text = format!("{title} job was not found [index={index}]");
            return ("failed", message(&text));
        };
        let about = format!("{title} job [{id}]");
        let explained = match api.call("GET", &format!("{}/{id}/_explain", self.path), None) {
            Ok(explained) => explained,
            Err(refused) => {
                let text = format!("Failed to get the status of {name} job [{id}] [index={index}]");
                return failed(&text, &refused.reason);
            }
        };
        let metadata = &explained[&id][self.metadata];
        let cause = match metadata["status"].as_str() {
            Some("finished") => {
                let text = format!("{about} completed [index={index}]");
                return ("completed", message(&text));
            }
            Some("failed") => metadata["failure_reason"]
                .as_str()
                .unwrap_or("null")
                .to_owned(),
            Some("stopped") => format!("{title} job was stopped"),
            _ => {
                let text = format!("{about} is still processing [index={index}]");
                return ("condition_not_met", message(&text));
            }
        };
        managed.failed_job = Some(id);
        failed(&format!("{about} failed [index={index}]"), &cause)
    }
}

/// What `explain` shows of the job of an action, by its `kind` and `id`.
pub(super) fn properties(kind: &str, id: Option<&str>, has_failed: bool) -> Value {
    if kind == TRANSFORM.name {
        let id = id.map_or_else(|| json!({}), |id| json!({"transform_id": id}));
        return json!({"transform_action_properties": id});
    }
    let mut shown = id.map_or_else(|| json!({}), |id| json!({"rollup_id": id}));
    if has_failed {
        shown["has_rollup_failed"] = json!(true);
    }
    shown
}
