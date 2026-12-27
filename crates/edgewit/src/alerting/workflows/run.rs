//! One run of a workflow: its monitors in order, then its triggers over what they found.

use std::collections::{BTreeMap, HashMap};

use edgewit_alerting::{
    monitor::Monitor,
    run::{Chain, Outcome, Ran},
    workflow::{Delegate, Workflow},
};
use serde_json::{Value, json};

use crate::{
    alerting::{
        kept::{self, Lines},
        run::{On, Run, new_id},
        store::{self, Stored},
    },
    indices::blocking,
    internal::Failed,
    security::audit::now_millis,
};

/// A document: its index and its id.
pub type Place = (String, String);

/// The run of a workflow that the run of a monitor is a part of.
pub struct Part<'a> {
    workflow: &'a str,
    execution: &'a str,
    /// Whether the monitor only notes its alerts for the workflow.
    audits: bool,
    /// The documents that it may look at; `None` for all.
    only: Option<Vec<&'a Place>>,
}

impl<'a> Run<'a> {
    /// The workflow for which this run only notes its alerts.
    pub(in crate::alerting) fn audit(&self) -> Option<&Part<'a>> {
        self.part.as_ref().filter(|part| part.audits)
    }

    /// The name of the run that ends at `end`.
    pub(in crate::alerting) fn execution(&self, end: i64) -> Result<String, Failed> {
        if let Some(part) = self.audit() {
            return Ok(part.execution.to_owned());
        }
        let id = self.id.map_or("", |(id, _)| id);
        Ok(format!("{id}_{end}_{}", new_id()?))
    }

    /// Who the positions of the monitor `id` belong to: a workflow has its own.
    pub(in crate::alerting) fn reader(&self, id: &str) -> String {
        self.audit()
            .map_or_else(|| id.to_owned(), |part| reader(part.workflow, id))
    }

    /// The query for the documents that it may look at; `None` when that is all.
    pub(in crate::alerting) fn only(&self) -> Option<Value> {
        let only = self.part.as_ref()?.only.as_ref()?;
        let mut indices: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (index, id) in only {
            indices.entry(index).or_default().push(id);
        }
        let of_index = |(index, ids)| json!({"bool": {"filter": [{"term": {"_index": index}}, {"terms": {"_id": ids}}]}});
        let of_indices: Vec<Value> = indices.into_iter().map(of_index).collect();
        // No clause at all would find every document.
        if of_indices.is_empty() {
            return Some(json!({"match_none": {}}));
        }
        Some(json!({"bool": {"should": of_indices}}))
    }

    /// Notes the alerts of `outcomes` for the workflow of `part`, with what else is in `lines`, and answers their ids.
    /// A run that is only tried keeps none.
    pub(in crate::alerting) async fn note(
        &self,
        part: &Part<'a>,
        outcomes: &mut [Outcome],
        mut lines: Lines,
        now: i64,
    ) -> Result<Vec<String>, Failed> {
        let alerts = outcomes.iter_mut();
        let alerts: Vec<_> = alerts
            .flat_map(|outcome| outcome.audited(part.workflow))
            .collect();
        if self.on.is_dry {
            return Ok(Vec::new());
        }
        lines.alerts(&[], &alerts, now)?;
        lines.write(self.on.api, self.on.engine).await?;
        Ok(alerts.into_iter().map(|alert| alert.id).collect())
    }
}

/// The name of the positions of the monitor `id` in `workflow`.
pub fn reader(workflow: &str, id: &str) -> String {
    format!("{workflow}-{id}")
}

/// One run of a workflow, which is stored.
pub struct Sequence<'a> {
    on: On<'a>,
    id: &'a str,
    version: u64,
    workflow: &'a Workflow,
}

impl<'a> On<'a> {
    /// A run of `workflow`, by its id and version.
    pub(in crate::alerting) fn workflow(
        self,
        (id, version): (&'a str, u64),
        workflow: &'a Workflow,
    ) -> Sequence<'a> {
        Sequence {
            on: self,
            id,
            version,
            workflow,
        }
    }
}

impl Sequence<'_> {
    /// Runs it for the time that ends at `end`, and answers what `_execute` does.
    ///
    /// # Errors
    ///
    /// A monitor is gone, or alerts cannot be read or kept. A search that fails is in the answer.
    pub(in crate::alerting) async fn at(&self, end: i64) -> Result<Value, Failed> {
        let start = now_millis();
        let execution = format!("{}_{end}_{}", self.id, new_id()?);
        let data = self.on.node.data_dir.clone();
        let stored = blocking(move || Ok(store::load(&data)?)).await;
        let stored = stored.map_err(|_| Failed::without_answer("the monitors cannot be read"))?;
        let mut found: HashMap<&str, Vec<Place>> = HashMap::new();
        let mut ran = Vec::new();
        for delegate in self.workflow.sequence() {
            let monitor = stored.monitors.get(&delegate.monitor);
            let (monitor, version) = read(delegate, monitor)?;
            let mut run = self
                .on
                .monitor(Some((&delegate.monitor, version)), &monitor);
            let mut sources = delegate.sources().peekable();
            let is_chained = sources.peek().is_some();
            let only = sources
                .filter_map(|source| found.get(source.as_str()))
                .flatten();
            run.part = Some(Part {
                workflow: self.id,
                execution: &execution,
                audits: self.workflow.audits,
                only: is_chained.then(|| only.collect()),
            });
            // Else the monitor has alerts of its own, which its own run may change.
            let busy = self.on.node.alerting.busy(&delegate.monitor);
            let _busy = if self.workflow.audits {
                None
            } else {
                Some(busy.lock().await)
            };
            let came = run.come(end).await?;
            drop(run);
            found.insert(&delegate.monitor, came.found);
            ran.push(Ran {
                monitor: delegate.monitor.clone(),
                answer: came.answer,
                alerts: came.alerts,
            });
        }
        let open = if self.on.is_dry {
            Vec::new()
        } else {
            kept::of_workflow(self.on.api, self.id).await?
        };
        let chain = Chain {
            workflow: self.workflow,
            id: self.id,
            version: self.version,
            execution: &execution,
            ran: &ran,
            start,
            now: now_millis(),
        };
        let mut without_id = None;
        let mut outcomes = chain.judge(&open, &mut || {
            new_id().unwrap_or_else(|failed| {
                without_id = Some(failed);
                String::new()
            })
        });
        if let Some(failed) = without_id {
            return Err(failed);
        }
        for outcome in &mut outcomes {
            self.on.tell(outcome).await;
            outcome.settle();
        }
        if !self.on.is_dry {
            let triggers = &self.workflow.triggers;
            let mut alerts = kept::without_trigger(&open, triggers, chain.now);
            alerts.extend(
                outcomes
                    .iter()
                    .flat_map(|outcome| outcome.alerts.iter().cloned()),
            );
            self.on.node.alerting.has_run(self.id, chain.now);
            let (api, engine) = (self.on.api, self.on.engine);
            kept::save(api, engine, self.on.shelf, (&open, &alerts), chain.now).await?;
        }
        Ok(chain.answer(&outcomes, now_millis()))
    }
}

/// The monitor of `delegate` as it is `stored`, and its version.
fn read(delegate: &Delegate, stored: Option<&Stored>) -> Result<(Monitor, u64), Failed> {
    let id = &delegate.monitor;
    let stored = stored.ok_or_else(|| Failed {
        status: 404,
        reason: format!("Can't find monitor with id: {id}"),
    })?;
    let monitor = Monitor::read(&stored.monitor);
    let monitor = monitor.map_err(|refusal| Failed::without_answer(refusal.reason))?;
    Ok((monitor, stored.version))
}
