//! `ml_inference` in an ingest pipeline (ADR 0345): sends fields of a document to a model, and puts what it says into
//! others.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ml-inference/>

use std::collections::BTreeMap;

use edgewit_ml::jsonpath::Path;
use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::{ErrorKind, IndexError},
    inference::{Inference, Input, Output, Task, all, text},
    ingest::{config::Config, document::Document},
};

#[derive(Debug)]
struct Infers {
    inference: Inference,
    /// Whether a field that is there gets another value.
    replaces: bool,
}

/// Parses `ml_inference`.
///
/// # Errors
///
/// Those of [`Inference::parse`].
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let replaces = config.boolean("override", false)?;
    Ok(Box::new(Infers {
        inference: Inference::parse(config, false)?,
        replaces,
    }))
}

impl Step for Infers {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let mut asked: Vec<(Vec<&Output>, String)> = Vec::new();
        for task in &self.inference.tasks {
            let outputs = self.open(doc, task);
            if !outputs.is_empty() {
                asked.push((outputs, self.payload(doc, task)?));
            }
        }
        if asked.is_empty() {
            return Ok(Flow::Continue);
        }
        let models = env.models.as_deref_mut().ok_or_else(|| {
            IndexError::of(
                ErrorKind::IllegalStateException,
                "no model can be asked here",
            )
        })?;
        let (outputs, payloads): (Vec<_>, Vec<_>) = asked.into_iter().unzip();
        let Some(answers) = self.inference.answers(models, &payloads)? else {
            // This run is thrown away.
            return Ok(Flow::Continue);
        };
        for (outputs, answer) in outputs.into_iter().zip(&answers) {
            for output in outputs {
                put(doc, output, self.inference.value(answer, output)?)?;
            }
        }
        Ok(Flow::Continue)
    }
}

impl Infers {
    /// Those of the outputs of `task` that have a place in `doc` where something is to be put.
    fn open<'a>(&self, doc: &Document, task: &'a Task) -> Vec<&'a Output> {
        let is_open = |output: &&Output| {
            self.replaces
                || output.part.is_none()
                || places(doc, &output.target)
                    .iter()
                    .any(|place| !doc.has(place))
        };
        task.outputs.iter().filter(is_open).collect()
    }

    fn payload(&self, doc: &Document, task: &Task) -> Result<String, IndexError> {
        let inputs = if self.inference.takes_all {
            all(doc.ctx())
        } else {
            let mut inputs = BTreeMap::new();
            for input in &task.inputs {
                match value(doc, input) {
                    Some(value) => {
                        inputs.insert(input.name.clone(), text(&value));
                    }
                    None if self.inference.ignore_missing => {}
                    None => {
                        return Err(IndexError::illegal_argument(format!(
                            "Cannot find field name defined from input map: {}",
                            input.written
                        )));
                    }
                }
            }
            inputs
        };
        self.inference.payload(inputs)
    }
}

/// What `doc` has for `input`.
fn value(doc: &Document, input: &Input) -> Option<Value> {
    if let Ok(value) = doc.get(&input.written) {
        return Some(value.clone());
    }
    let ctx = Value::Object(doc.ctx().clone());
    let found = input.path.read_or_null(&ctx);
    found.filter(|found| !(found.is_null() || found.as_array().is_some_and(Vec::is_empty)))
}

/// The paths in `doc` that `target` stands for: with a `*` in it one for each item of a list. The last name need not be
/// there, but what is around it has to.
fn places(doc: &Document, target: &str) -> Vec<String> {
    let target = target.strip_prefix("$.").unwrap_or(target);
    let Some((around, last)) = target.rsplit_once('.') else {
        return vec![target.to_owned()];
    };
    if doc.get(around).is_ok() {
        return vec![target.to_owned()];
    }
    let ctx = Value::Object(doc.ctx().clone());
    let around = Path::parse(around).map(|path| path.places(&ctx));
    around
        .unwrap_or_default()
        .into_iter()
        .map(|around| format!("{around}.{last}"))
        .collect()
}

/// Puts `value` where `output` says: a list goes to several places one by one.
fn put(doc: &mut Document, output: &Output, value: Value) -> Result<(), IndexError> {
    let places = places(doc, &output.target);
    if let [place] = places.as_slice() {
        return doc.set(place, value);
    }
    let Value::Array(values) = value else {
        return Err(IndexError::illegal_argument(
            "Model output is not an array, cannot assign to array in documents.",
        ));
    };
    if values.len() != places.len() {
        let reason = format!(
            "the prediction field: {} is an array in size of {} but the document field array from field {} is in size of {}",
            output.part.as_deref().unwrap_or("null"),
            values.len(),
            output.target,
            places.len()
        );
        return Err(IndexError::of(ErrorKind::RuntimeException, reason));
    }
    let mut places = places.iter().zip(values);
    places.try_for_each(|(place, value)| doc.set(place, value))
}

#[cfg(test)]
mod tests;
