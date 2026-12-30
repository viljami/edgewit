//! What each processor did to one search: what `verbose_pipeline` shows, and what is counted.

use std::sync::Arc;

use serde_json::{Value, json};

use super::counts::{Counts, Half, Running, named};
use crate::error::IndexError;

/// Where a pipeline is counted, and as what.
#[derive(Debug, Default)]
pub(super) struct Counted {
    pub(super) id: String,
    pub(super) counts: Arc<Counts>,
}

/// The type and the tag of a processor.
#[derive(Debug)]
pub(super) struct Name {
    pub(super) kind: String,
    pub(super) tag: Option<String>,
}

/// The processors of one search.
#[derive(Debug, Default)]
pub struct Watch {
    /// Whether the search has `verbose_pipeline`: what fails is shown then, and the next processor goes on.
    tells: bool,
    whole: Option<Running>,
    /// The processor that runs or waits for a model, and what it was given.
    now: Option<(Running, Value)>,
    done: Vec<Value>,
}

impl Watch {
    /// That of a search which has `verbose_pipeline` if it `tells`.
    #[must_use]
    pub fn new(tells: bool) -> Self {
        Self {
            tells,
            ..Self::default()
        }
    }

    /// The one for the answer to the search of `self`.
    #[must_use]
    pub fn after(&self) -> Self {
        Self {
            tells: self.tells,
            done: self.done.clone(),
            ..Self::default()
        }
    }

    /// What `verbose_pipeline` shows; `None` without it, and for a pipeline without processors.
    #[must_use]
    pub fn shown(self) -> Option<Value> {
        (!self.done.is_empty()).then_some(Value::Array(self.done))
    }

    /// Notes that the processors of a `half` of a pipeline start, if they are not at work yet.
    pub(super) fn open(&mut self, of: &Counted, half: Half) {
        let start = || Running::start(&of.counts, &of.id, (half, None));
        self.whole.get_or_insert_with(start);
    }

    /// Notes that they are through.
    pub(super) fn close(&mut self, failed: bool) {
        if let Some(whole) = self.whole.take() {
            whole.end(failed);
        }
    }

    /// Notes that a processor starts with `input`, if it did not before it waited for a model.
    pub(super) fn start(
        &mut self,
        of: &Counted,
        (half, name): (Half, &Name),
        input: impl FnOnce() -> Value,
    ) {
        if self.now.is_none() {
            let part = (half, Some(named(&name.kind, name.tag.as_deref())));
            let running = Running::start(&of.counts, &of.id, part);
            let input = if self.tells { input() } else { Value::Null };
            self.now = Some((running, input));
        }
    }

    /// Notes that it `ran`, and what it left. `ignored` says that the search goes on after a failure.
    ///
    /// # Errors
    ///
    /// Its failure, if the search does not go on.
    pub(super) fn end(
        &mut self,
        name: &Name,
        (ran, ignored): (Result<(), IndexError>, bool),
        output: impl FnOnce() -> Value,
    ) -> Result<(), IndexError> {
        let Some((running, input)) = self.now.take() else {
            return ran;
        };
        let took = running.end(ran.is_err());
        if self.tells {
            let millis = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
            let mut shown = json!({
                "processor_name": name.kind, "duration_millis": millis, "status": "success",
                "input_data": input, "output_data": null,
            });
            if let Some(tag) = &name.tag {
                shown["tag"] = json!(tag);
            }
            match &ran {
                Ok(()) => shown["output_data"] = output(),
                Err(failure) => {
                    shown["status"] = json!("fail");
                    shown["error"] = json!(failure.reason);
                }
            }
            self.done.push(shown);
        }
        ran.or_else(|failure| {
            if self.tells || ignored {
                Ok(())
            } else {
                Err(failure)
            }
        })
    }
}

#[cfg(test)]
mod tests;
