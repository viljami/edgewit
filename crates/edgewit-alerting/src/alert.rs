//! An alert: that a trigger fired, since when, and who was told.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{comment::Comment, run::Chain, trigger::Trigger};

/// How many errors an alert remembers.
const MAX_ERRORS: usize = 10;

/// The index of the alerts that are open, and the start of the names of those with the alerts of each day that ended.
pub const OPEN: &str = ".opendistro-alerting-alerts";
pub const HISTORY: &str = ".opendistro-alerting-alert-history-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Active,
    Acknowledged,
    Completed,
    Error,
    Deleted,
    /// Only noted for the workflow that ran the monitor.
    Audit,
}

/// The fields as OpenSearch shows and keeps them, without `version`, which the index knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub monitor_id: String,
    /// The workflow that it is of, or that ran its monitor.
    #[serde(default)]
    pub workflow_id: String,
    #[serde(default)]
    workflow_name: String,
    #[serde(default)]
    pub associated_alert_ids: Vec<String>,
    #[serde(default)]
    schema_version: i64,
    /// -1 for an alert of a workflow, which has no monitor.
    pub monitor_version: i64,
    pub monitor_name: String,
    pub execution_id: String,
    pub trigger_id: String,
    pub trigger_name: String,
    #[serde(default)]
    pub finding_ids: Vec<String>,
    #[serde(default)]
    pub related_doc_ids: Vec<String>,
    pub state: State,
    pub error_message: Option<String>,
    #[serde(default)]
    pub alert_history: Vec<Failure>,
    pub severity: String,
    #[serde(default)]
    pub action_execution_results: Vec<Told>,
    pub start_time: i64,
    pub last_notification_time: Option<i64>,
    pub end_time: Option<i64>,
    pub acknowledged_time: Option<i64>,
    /// The bucket of a bucket-level alert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agg_alert_content: Option<Value>,
    /// The PPL query that its monitor asks, and the rows that it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query_results: Vec<Value>,
    /// The clusters that a cluster metrics monitor found something in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clusters: Vec<String>,
    /// Its newest comments, which are kept elsewhere: only there while a message may show them.
    #[serde(skip)]
    pub comments: Vec<Comment>,
}

/// An error, and when it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub timestamp: i64,
    pub message: String,
}

/// When an action last sent something about an alert, and how often it did not since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub action_id: String,
    pub last_execution_time: Option<i64>,
    pub throttled_count: u64,
}

/// What a new alert is about.
#[derive(Debug, Clone, Copy)]
pub struct Origin<'a> {
    pub monitor_id: &'a str,
    pub monitor_version: u64,
    pub monitor_name: &'a str,
    pub execution_id: &'a str,
    pub trigger_id: &'a str,
    pub trigger_name: &'a str,
    pub severity: &'a str,
}

impl Alert {
    #[must_use]
    pub fn new(id: String, origin: Origin<'_>, now: i64) -> Self {
        Self {
            id,
            monitor_id: origin.monitor_id.to_owned(),
            workflow_id: String::new(),
            workflow_name: String::new(),
            associated_alert_ids: Vec::new(),
            schema_version: 6,
            monitor_version: i64::try_from(origin.monitor_version).unwrap_or(i64::MAX),
            monitor_name: origin.monitor_name.to_owned(),
            execution_id: origin.execution_id.to_owned(),
            trigger_id: origin.trigger_id.to_owned(),
            trigger_name: origin.trigger_name.to_owned(),
            finding_ids: Vec::new(),
            related_doc_ids: Vec::new(),
            state: State::Active,
            error_message: None,
            alert_history: Vec::new(),
            severity: origin.severity.to_owned(),
            action_execution_results: Vec::new(),
            start_time: now,
            last_notification_time: Some(now),
            end_time: None,
            acknowledged_time: None,
            agg_alert_content: None,
            query: None,
            query_results: Vec::new(),
            clusters: Vec::new(),
            comments: Vec::new(),
        }
    }

    /// A new one of the workflow in `chain`, about the `associated` alerts of its monitors.
    #[must_use]
    pub fn of_workflow(
        id: String,
        chain: &Chain<'_>,
        trigger: &Trigger,
        associated: Vec<String>,
    ) -> Self {
        let origin = Origin {
            monitor_id: "",
            monitor_version: 0,
            monitor_name: "",
            execution_id: chain.execution,
            trigger_id: &trigger.id,
            trigger_name: &trigger.name,
            severity: &trigger.severity,
        };
        Self {
            workflow_id: chain.id.to_owned(),
            workflow_name: chain.workflow.name.clone(),
            associated_alert_ids: associated,
            monitor_version: -1,
            ..Self::new(id, origin, chain.now)
        }
    }

    /// Makes it one that is only noted for the workflow `id`.
    #[must_use]
    pub fn audited(mut self, id: &str) -> Self {
        self.state = State::Audit;
        id.clone_into(&mut self.workflow_id);
        self
    }

    /// The trigger still fires, or could not tell because of `error`.
    pub fn goes_on(&mut self, error: Option<&str>, now: i64) {
        self.last_notification_time = Some(now);
        self.error_message = error.map(str::to_owned);
        self.state = if error.is_some() {
            State::Error
        } else {
            State::Active
        };
        if let Some(message) = error {
            let message = message.to_owned();
            let failure = Failure {
                timestamp: now,
                message,
            };
            self.alert_history.insert(0, failure);
            self.alert_history.truncate(MAX_ERRORS);
        }
    }

    /// It ends as `state`: completed, or deleted with its trigger.
    pub fn ends(&mut self, state: State, now: i64) {
        self.state = state;
        self.end_time = Some(now);
        if state == State::Completed {
            self.error_message = None;
        }
    }

    /// Whether it is over, and belongs into the history. One about a document is once somebody takes care of it, because
    /// no later run looks at that document.
    #[must_use]
    pub fn is_over(&self) -> bool {
        let is_told = self.state == State::Acknowledged && !self.related_doc_ids.is_empty();
        is_told || matches!(self.state, State::Completed | State::Deleted | State::Audit)
    }

    /// Somebody takes care of it.
    ///
    /// # Errors
    ///
    /// Why it cannot be acknowledged.
    pub fn acknowledge(&mut self, now: i64) -> Result<(), &'static str> {
        match self.state {
            State::Active => {
                self.state = State::Acknowledged;
                self.acknowledged_time = Some(now);
                Ok(())
            }
            State::Acknowledged => Err("Alert has already been acknowledged."),
            State::Error => Err("Alert is in an error state and can't be acknowledged."),
            State::Completed | State::Deleted | State::Audit => {
                Err("Alert is already completed and can't be acknowledged.")
            }
        }
    }

    /// The key that a run finds its bucket by; empty for an alert about the whole result.
    #[must_use]
    pub fn key(&self) -> String {
        self.bucket_keys().join("#")
    }

    fn bucket_keys(&self) -> Vec<&str> {
        let content = self.agg_alert_content.as_ref();
        let keys = content.and_then(|content| content["bucket_keys"].as_array());
        keys.into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    }

    /// When `action` last sent something about it.
    #[must_use]
    pub fn told(&self, action: &str) -> Option<i64> {
        let mut told = self.action_execution_results.iter();
        told.find(|told| told.action_id == action)?
            .last_execution_time
    }

    /// Notes that `action` sent something at `at`, or that it had to wait.
    pub fn tell(&mut self, action: &str, at: Option<i64>) {
        let told = &mut self.action_execution_results;
        let known = told.iter_mut().find(|told| told.action_id == action);
        match (known, at) {
            (Some(told), Some(at)) => {
                told.last_execution_time = Some(at);
                told.throttled_count = 0;
            }
            (Some(told), None) => told.throttled_count += 1,
            (None, at) => told.push(Told {
                action_id: action.to_owned(),
                last_execution_time: at,
                throttled_count: u64::from(at.is_none()),
            }),
        }
    }

    /// What messages can say about the alert.
    #[must_use]
    pub fn model(&self) -> Value {
        let mut alert = json!({
            "id": self.id,
            "state": self.state,
            "severity": self.severity,
            "error_message": self.error_message,
            "execution_id": self.execution_id,
            "start_time": self.start_time,
            "last_notification_time": self.last_notification_time,
            "end_time": self.end_time,
            "acknowledged_time": self.acknowledged_time,
            "bucket_keys": null,
            "parent_bucket_path": null,
            "comments": self.comments.iter().map(Comment::model).collect::<Vec<_>>(),
        });
        if let Some(content) = &self.agg_alert_content {
            alert["bucket_keys"] = json!(self.bucket_keys().join(","));
            alert["parent_bucket_path"] = content["parent_bucket_path"].clone();
            alert["bucket"] = content["bucket"].clone();
        }
        alert
    }
}

/// The settings and mappings of the indices that alerts are kept in.
#[must_use]
pub fn index() -> Value {
    let words =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});
    let keyword = json!({"type": "keyword"});
    let date = json!({"type": "date"});
    let number = json!({"type": "long"});
    json!({
        "settings": {"index": {"hidden": true, "number_of_shards": 1, "auto_expand_replicas": "0-1"}},
        "mappings": {"dynamic": false, "properties": {
            "id": keyword,
            "monitor_id": keyword,
            "monitor_version": number,
            "workflow_id": keyword,
            "workflow_name": words,
            "monitor_name": words,
            "execution_id": keyword,
            "trigger_id": keyword,
            "trigger_name": words,
            "state": keyword,
            "severity": keyword,
            "error_message": {"type": "text"},
            "start_time": date,
            "last_notification_time": date,
            "end_time": date,
            "acknowledged_time": date,
            "agg_alert_content": {"properties": {
                "parent_bucket_path": keyword,
                "bucket_keys": keyword,
            }},
            "query": {"type": "text"},
            // Every monitor has its own columns: with a mapping they would clash.
            "clusters": {"type": "keyword"},
            "query_results": {"type": "object", "enabled": false},
        }},
    })
}

#[cfg(test)]
mod tests;
