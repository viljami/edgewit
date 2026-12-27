//! The templates of a cluster and how far each is.

use std::collections::BTreeSet;

use edgewit_find::table::Table;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Refusal,
    state::{Resource, Stage, State},
    template::Template,
};

/// The indices that OpenSearch keeps them in.
pub const TEMPLATES: &str = ".plugins-flow-framework-templates";
pub const STATES: &str = ".plugins-flow-framework-state";

/// The most workflows that there can be, whatever the setting says.
pub const MOST: usize = 10_000;

/// Why a workflow failed whose node went away.
const LOST: &str = "The node that carried out the workflow stopped";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    pub templates: Table<Template>,
    pub states: Table<State>,
}

fn unknown(id: &str) -> Refusal {
    let reason = format!("Failed to retrieve template ({id}) from global context.");
    Refusal::new(404, reason)
}

impl Registry {
    /// Ends the workflows that nobody carries out any more: those that are not `running`.
    pub fn end_lost(&mut self, running: &BTreeSet<String>, now: i64) {
        for (id, kept) in &mut self.states.entries {
            let state = &mut kept.body;
            if state.stage == Stage::Provisioning && !running.contains(id) {
                state.stage = Stage::Failed;
                state.error = Some(LOST.to_owned());
                state.end = Some(now);
            }
        }
    }

    /// Keeps the new `template` as `id`, unless there are `most` already.
    ///
    /// # Errors
    ///
    /// There are.
    pub fn create(
        &mut self,
        id: &str,
        mut template: Template,
        most: usize,
        now: i64,
    ) -> Result<(), Refusal> {
        if self.templates.entries.len() >= most {
            let reason = format!("Maximum workflows limit reached: {most}");
            return Err(Refusal::bad(reason));
        }
        template.created_time = now;
        template.last_updated_time = now;
        self.templates.put(id, template);
        self.states.put(id, State::default());
        Ok(())
    }

    /// The template `id`.
    ///
    /// # Errors
    ///
    /// 404 without it.
    pub fn template(&self, id: &str) -> Result<&Template, Refusal> {
        if self.templates.is_unused() {
            let reason = "There are no templates in the global_context";
            return Err(Refusal::new(404, reason));
        }
        self.templates.get(id).ok_or_else(|| unknown(id))
    }

    /// The state of the workflow `id`.
    ///
    /// # Errors
    ///
    /// 404 without it.
    pub fn state(&self, id: &str) -> Result<&State, Refusal> {
        let begun = if self.states.is_unused() {
            "Failed to get workflow status of:"
        } else {
            "Fail to find workflow status of"
        };
        let state = self.states.get(id);
        state.ok_or_else(|| Refusal::new(404, format!("{begun} {id}")))
    }

    fn stage(&self, id: &str) -> Stage {
        self.states
            .get(id)
            .map_or(Stage::NotStarted, |state| state.stage)
    }

    /// Puts `template` in place of the one with `id`.
    ///
    /// # Errors
    ///
    /// 404 without it, 400 when it was carried out.
    pub fn replace(&mut self, id: &str, template: Template, now: i64) -> Result<(), Refusal> {
        let old = self.templates.get(id).ok_or_else(|| unknown(id))?;
        let template = renewed(template, old, now);
        if self.stage(id) != Stage::NotStarted {
            return Err(Refusal::bad(format!(
                "The template can not be updated unless its provisioning state is NOT_STARTED: {id}. \
                 Deprovision the workflow to reset the state."
            )));
        }
        self.templates.put(id, template);
        Ok(())
    }

    /// Changes only the fields in `body` of the template `id`, whether it was carried out or not.
    ///
    /// # Errors
    ///
    /// 404 without it, 400 for something else than such fields.
    pub fn change(&mut self, id: &str, body: &Value, now: i64) -> Result<(), Refusal> {
        let old = self.templates.get(id).ok_or_else(|| unknown(id))?;
        let mut template = old.changed(body)?;
        template.last_updated_time = now;
        self.templates.put(id, template);
        Ok(())
    }

    /// Notes that the workflow `id` is carried out from now on.
    ///
    /// # Errors
    ///
    /// 404 without it, 400 when it was carried out before.
    pub fn begin(&mut self, id: &str, now: i64) -> Result<(), Refusal> {
        let mut template = self.templates.get(id).ok_or_else(|| unknown(id))?.clone();
        let stage = self.stage(id);
        if stage != Stage::NotStarted {
            return Err(Refusal::bad(format!(
                "The workflow provisioning state is {} and can not be provisioned unless its state is \
                 NOT_STARTED: {id}. Deprovision the workflow to reset the state.",
                stage.progress()
            )));
        }
        template.last_provisioned_time = Some(now);
        self.templates.put(id, template);
        let begun = State {
            stage: Stage::Provisioning,
            start: Some(now),
            ..State::default()
        };
        self.states.put(id, begun);
        Ok(())
    }

    /// Whether the workflow `id` can be carried out again with another template; what it had and made.
    ///
    /// # Errors
    ///
    /// 404 without it, 400 when it was not carried out or is just now.
    pub fn done(&self, id: &str) -> Result<(&Template, &[Resource]), Refusal> {
        let template = self.templates.get(id).ok_or_else(|| unknown(id))?;
        let state = self.states.get(id);
        let state = state.filter(|state| matches!(state.stage, Stage::Completed | Stage::Failed));
        let resources = state.map(|state| state.resources.as_slice());
        let resources = resources.ok_or_else(|| {
            Refusal::bad(format!(
                "The template can not be reprovisioned unless its provisioning state is DONE or FAILED: {id}"
            ))
        })?;
        Ok((template, resources))
    }

    /// Notes that the workflow `id` is carried out again, with `template`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::done`].
    pub fn begin_again(&mut self, id: &str, template: Template, now: i64) -> Result<(), Refusal> {
        let (old, resources) = self.done(id)?;
        let mut template = renewed(template, old, now);
        template.last_provisioned_time = Some(now);
        let state = State {
            stage: Stage::Provisioning,
            start: Some(now),
            resources: resources.to_vec(),
            ..State::default()
        };
        self.templates.put(id, template);
        self.states.put(id, state);
        Ok(())
    }

    /// Changes the state of the workflow `id`, if it has one.
    fn edit(&mut self, id: &str, edit: impl FnOnce(&mut State)) {
        if let Some(mut state) = self.states.get(id).cloned() {
            edit(&mut state);
            self.states.put(id, state);
        }
    }

    /// Notes what a step made.
    pub fn made(&mut self, id: &str, made: Vec<Resource>) {
        self.edit(id, |state| state.resources.extend(made));
    }

    /// Notes that the workflow `id` is over, with what went wrong if anything did.
    pub fn end(&mut self, id: &str, error: Option<String>, now: i64) {
        self.edit(id, |state| {
            state.stage = if error.is_some() {
                Stage::Failed
            } else {
                Stage::Completed
            };
            state.error = error;
            state.end = Some(now);
        });
    }

    /// What the workflow `id` made, which can be removed.
    ///
    /// # Errors
    ///
    /// 404 without its state, 400 while it is carried out.
    pub fn removable(&self, id: &str) -> Result<Vec<Resource>, Refusal> {
        let state = self.states.get(id).ok_or_else(|| {
            let reason = format!("Failed to get workflow state for workflow {id}");
            Refusal::new(404, reason)
        })?;
        if state.stage == Stage::Provisioning {
            return Err(Refusal::bad(format!(
                "The workflow can not be deprovisioned while its provisioning state is IN_PROGRESS: {id}"
            )));
        }
        Ok(state.resources.clone())
    }

    /// Notes that of what the workflow `id` made only `left` is there. Without anything it begins anew, and is forgotten
    /// when its template is gone.
    pub fn removed(&mut self, id: &str, left: Vec<Resource>, now: i64) {
        if !left.is_empty() {
            self.edit(id, |state| {
                state.stage = Stage::Completed;
                state.end = Some(now);
                state.resources = left;
            });
        } else if self.templates.get(id).is_some() {
            self.states.put(id, State::default());
        } else {
            self.states.remove(STATES, id);
        }
    }

    /// Removes the template `id`, and its state when nothing that it made is there, or it is to be `cleared`.
    ///
    /// # Errors
    ///
    /// 404 before there ever was a template.
    pub fn delete(&mut self, id: &str, cleared: bool) -> Result<Value, Refusal> {
        if self.templates.is_unused() {
            let reason = "There are no templates in the global context";
            return Err(Refusal::new(404, reason));
        }
        let is_over = self.states.get(id).is_some_and(|state| {
            state.stage != Stage::Provisioning && (cleared || state.resources.is_empty())
        });
        if is_over {
            self.states.remove(STATES, id);
        }
        Ok(self.templates.remove(TEMPLATES, id))
    }
}

/// `template` in place of `old`.
fn renewed(mut template: Template, old: &Template, now: i64) -> Template {
    template.created_time = old.created_time;
    template.last_provisioned_time = old.last_provisioned_time;
    template.last_updated_time = now;
    template
}

#[cfg(test)]
mod tests;
