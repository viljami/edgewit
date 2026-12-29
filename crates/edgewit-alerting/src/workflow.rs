//! A workflow: monitors that run in order, and triggers over which of them found something. OpenSearch also calls it a
//! composite monitor.

use std::{collections::BTreeMap, fmt::Write as _};

use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, flag, list, needed, object, text},
    monitor::{Kind, Monitor},
    schedule::Schedule,
    trigger::{Trigger, When},
};

/// The first version whose nodes run workflows.
pub const SINCE: (u64, u64) = (23, 5);

#[derive(Debug, Clone, PartialEq)]
pub struct Workflow {
    pub name: String,
    /// When it was turned on, in milliseconds since 1970; `None` while it is off.
    pub enabled: Option<i64>,
    pub schedule: Schedule,
    /// As they were given; [`Self::sequence`] has them in order.
    delegates: Vec<Delegate>,
    pub triggers: Vec<Trigger>,
    /// When it was last changed.
    pub updated: i64,
    /// Whether its monitors only note what they find. Else they send their own messages, and the triggers see nothing.
    pub audits: bool,
}

/// A monitor in a workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegate {
    order: i64,
    pub monitor: String,
    findings: Option<Findings>,
}

/// The monitors whose documents a monitor looks at, as they were given.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Findings {
    monitor: Option<String>,
    monitors: Vec<String>,
}

/// Why a workflow is refused, by the kind of error that OpenSearch answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// `illegal_argument_exception`
    Argument(String),
    /// `action_request_validation_exception`
    Validation(String),
    Alerting(Refusal),
}

impl From<Refusal> for Refused {
    fn from(refusal: Refusal) -> Self {
        Self::Alerting(refusal)
    }
}

fn argument(reason: &str) -> Refused {
    Refused::Argument(reason.to_owned())
}

impl Workflow {
    /// The workflow in a request, at the time `now`. `make_id` gives an id to triggers and actions without one.
    ///
    /// # Errors
    ///
    /// A field is missing or cannot be used, or the monitors are in no order.
    pub fn parse(
        body: &Value,
        now: i64,
        make_id: &mut dyn FnMut() -> String,
    ) -> Result<Self, Refused> {
        let fields = object(body, "workflow")?;
        if let Some(kind) = text(fields, "workflow_type")?.filter(|kind| kind != "composite") {
            return Err(Refusal::bad(format!(
                "Workflow type should be one of [composite], not [{kind}]"
            ))
            .into());
        }
        let delegates = delegates(fields)?;
        let triggers = triggers(fields, make_id)?;
        let name = text(fields, "name")?.ok_or_else(|| argument("Workflow name is null"))?;
        let schedule = fields
            .get("schedule")
            .filter(|schedule| !schedule.is_null());
        let schedule = schedule.ok_or_else(|| argument("Workflow schedule is null"))?;
        in_order(&delegates).map_err(Refused::Validation)?;
        Ok(Self {
            name,
            enabled: flag(fields, "enabled")?.unwrap_or(true).then_some(now),
            schedule: Schedule::parse(Some(schedule))?,
            delegates,
            triggers,
            updated: now,
            audits: flag(fields, "audit_delegate_monitor_alerts")?.unwrap_or(true),
        })
    }

    /// The workflow that [`Self::render`] wrote.
    ///
    /// # Errors
    ///
    /// Those of [`Self::parse`].
    pub fn read(rendered: &Value) -> Result<Self, Refused> {
        let updated = rendered["last_update_time"].as_i64().unwrap_or(0);
        let mut workflow = Self::parse(rendered, updated, &mut String::new)?;
        workflow.enabled = rendered["enabled_time"].as_i64();
        Ok(workflow)
    }

    /// Takes the time it was turned on from the workflow it replaces, when both are on.
    #[must_use]
    pub fn replacing(mut self, before: &Self) -> Self {
        self.enabled = self.enabled.map(|now| before.enabled.unwrap_or(now));
        self
    }

    /// The workflow as the API shows it.
    #[must_use]
    pub fn render(&self) -> Value {
        let delegates: Vec<Value> = self.delegates.iter().map(Delegate::render).collect();
        let triggers: Vec<Value> = self.triggers.iter().map(Trigger::render).collect();
        json!({
            "type": "workflow",
            "schema_version": 9,
            "name": self.name,
            "workflow_type": "composite",
            "enabled": self.enabled.is_some(),
            "enabled_time": self.enabled,
            "schedule": self.schedule.render(),
            "inputs": [{"composite_input": {"sequence": {"delegates": delegates}}}],
            "triggers": triggers,
            "last_update_time": self.updated,
            "owner": "alerting",
            "audit_delegate_monitor_alerts": self.audits,
        })
    }

    /// The monitors in the order in which they run.
    #[must_use]
    pub fn sequence(&self) -> Vec<&Delegate> {
        let mut delegates: Vec<&Delegate> = self.delegates.iter().collect();
        delegates.sort_by_key(|delegate| delegate.order);
        delegates
    }

    /// Whether the monitor `id` is one of its monitors.
    #[must_use]
    pub fn runs(&self, id: &str) -> bool {
        self.delegates.iter().any(|delegate| delegate.monitor == id)
    }

    /// Checks it against the monitors that are there.
    ///
    /// # Errors
    ///
    /// A monitor is not there, or one is to look at the findings of another that makes none, or not in all its indices.
    pub fn check(&self, monitors: &BTreeMap<String, Monitor>) -> Result<(), Refusal> {
        let sequence = self.sequence();
        let missing = sequence.iter().map(|delegate| delegate.monitor.as_str());
        let missing: Vec<&str> = missing.filter(|id| !monitors.contains_key(*id)).collect();
        if missing.len() == sequence.len() {
            return Err(Refusal::status(
                403,
                format!(
                    "User doesn't have read permissions for one or more configured monitors {}",
                    missing.join(", ")
                ),
            ));
        }
        if !missing.is_empty() {
            return Err(Refusal::bad(format!(
                "{} are not valid monitor ids",
                missing.join(", ")
            )));
        }
        for delegate in sequence {
            let kind = monitors[&delegate.monitor].kind;
            if kind == Kind::Ppl {
                // OpenSearch keeps it, and each of its runs fails with these words.
                return Err(Refusal::bad(format!(
                    "Unsupported monitor type {}",
                    kind.name()
                )));
            }
            for source in delegate.sources() {
                let (of, source) = (&monitors[&delegate.monitor], &monitors[source]);
                if source.kind == Kind::Query {
                    return Err(Refusal::bad(
                        "Query level monitor can't be part of chained findings",
                    ));
                }
                if source.kind != Kind::Document {
                    return Err(Refusal::bad(format!(
                        "A {} has no findings in Edgewit: chain a doc_level_monitor",
                        source.kind.name()
                    )));
                }
                let (ours, theirs) = (of.indices(), source.indices());
                if theirs.iter().any(|index| !ours.contains(index)) {
                    // The brace is OpenSearch's.
                    return Err(Refusal::bad(format!(
                        "Delegate monitor indices {} doesn't query all of chained findings monitor's indices {}}}",
                        ours.join(", "),
                        theirs.join(", ")
                    )));
                }
            }
        }
        Ok(())
    }

    /// What messages can say about it: `ctx.monitor`.
    #[must_use]
    pub fn model(&self, id: &str, version: u64) -> Value {
        json!({"_id": id, "_version": version, "name": self.name, "enabled": self.enabled.is_some()})
    }
}

impl Delegate {
    fn parse(value: &Value) -> Result<Self, Refused> {
        let fields = object(value, "delegate")?;
        let order = fields.get("order").and_then(Value::as_i64).unwrap_or(0);
        if order <= 0 {
            return Err(argument("Invalid delgate order"));
        }
        let findings = fields.get("chained_monitor_findings");
        let findings = findings.filter(|findings| !findings.is_null());
        Ok(Self {
            order,
            monitor: needed(fields, "monitor_id")?,
            findings: findings.map(Findings::parse).transpose()?,
        })
    }

    fn render(&self) -> Value {
        let mut delegate = json!({"order": self.order, "monitor_id": self.monitor});
        if let Some(findings) = &self.findings {
            delegate["chained_monitor_findings"] =
                json!({"monitor_id": findings.monitor, "monitor_ids": findings.monitors});
        }
        delegate
    }

    /// The monitors that say which documents it looks at; none when it looks at all.
    pub fn sources(&self) -> impl Iterator<Item = &String> {
        let findings = self.findings.iter();
        findings.flat_map(|findings| findings.monitor.iter().chain(&findings.monitors))
    }
}

impl Findings {
    fn parse(value: &Value) -> Result<Self, Refused> {
        let fields = object(value, "chained_monitor_findings")?;
        let monitors = list(fields, "monitor_ids")?.iter();
        let findings = Self {
            monitor: text(fields, "monitor_id")?.filter(|id| !id.is_empty()),
            monitors: monitors
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        };
        if findings.monitor.is_none() && findings.monitors.is_empty() {
            return Err(argument(
                "at least one of fields, 'monitorIds' and 'monitorId' should be provided",
            ));
        }
        Ok(findings)
    }
}

fn delegates(fields: &Fields) -> Result<Vec<Delegate>, Refused> {
    let inputs = list(fields, "inputs")?;
    if inputs.len() > 1 {
        return Err(argument("Workflows can only have 1 search input."));
    }
    let Some(input) = inputs.first() else {
        return Err(Refused::Validation(
            "Input list can not be empty.".to_owned(),
        ));
    };
    let input = object(input, "input")?.get("composite_input");
    let input = input.ok_or_else(|| Refusal::bad("A workflow needs a [composite_input] input"))?;
    let sequence = object(input, "composite_input")?.get("sequence");
    let sequence = sequence.ok_or_else(|| Refusal::bad("[sequence] is missing"))?;
    let delegates = list(object(sequence, "sequence")?, "delegates")?.iter();
    delegates.map(Delegate::parse).collect()
}

fn triggers(fields: &Fields, make_id: &mut dyn FnMut() -> String) -> Result<Vec<Trigger>, Refused> {
    let triggers = list(fields, "triggers")?.iter();
    let triggers = triggers.map(|trigger| Trigger::parse(trigger, make_id));
    let triggers = triggers.collect::<Result<Vec<_>, _>>()?;
    let fits = |trigger: &&Trigger| !matches!(trigger.when, When::Monitors { .. });
    if let Some(trigger) = triggers.iter().find(fits) {
        return Err(Refused::Argument(format!(
            "Incompatible trigger [{}] for workflow. ",
            trigger.name
        )));
    }
    let mut ids: Vec<&str> = triggers.iter().map(|trigger| trigger.id.as_str()).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Refusal::bad("Duplicate trigger ids are not allowed").into());
    }
    Ok(triggers)
}

/// Refuses monitors that are named twice, that have the same place, or that need the findings of a later one.
fn in_order(delegates: &[Delegate]) -> Result<(), String> {
    if delegates.is_empty() {
        return Err("Delegates list can not be empty.".to_owned());
    }
    for (at, delegate) in delegates.iter().enumerate() {
        let others = &delegates[..at];
        if others.iter().any(|other| other.monitor == delegate.monitor) {
            return Err("Duplicate delegates not allowed".to_owned());
        }
        if others.iter().any(|other| other.order == delegate.order) {
            return Err(
                "Sequence ordering of delegate monitor shouldn't contain duplicate order values"
                    .to_owned(),
            );
        }
    }
    for delegate in delegates {
        for source in delegate.sources() {
            let mut reason = format!("Chained Findings Monitor {source} ");
            match delegates.iter().find(|other| other.monitor == *source) {
                None => reason.push_str("doesn't exist in sequence"),
                Some(other) if other.order >= delegate.order => {
                    let _ = write!(
                        reason,
                        "should be executed before monitor {}",
                        delegate.monitor
                    );
                }
                Some(_) => continue,
            }
            return Err(reason);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
