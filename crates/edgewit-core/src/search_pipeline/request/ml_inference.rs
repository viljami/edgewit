//! `ml_inference` before a search (ADR 0345): sends parts of the search to a model, and puts what it says into the
//! search, or into a template that takes the search's place.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/ml-inference-search-request/>

use std::collections::BTreeMap;

use edgewit_ml::{jsonpath::Path, template};
use serde_json::{Map, Value};

use super::{State, Step};
use crate::{
    error::IndexError,
    inference::{Inference, Output, Task, from_refusal, text},
    ingest::{config::Config, java},
    search::request,
    search_pipeline::long::write_out,
};

#[derive(Debug)]
struct Infers {
    inference: Inference,
    /// The search that takes the place of the one that came.
    template: Option<String>,
}

/// Parses `ml_inference`.
///
/// # Errors
///
/// Those of [`Inference::parse`], and OpenSearch's refusal of a processor that asks for nothing or uses nothing.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let template = config.opt_string("query_template")?;
    let inference = Inference::parse(config, true)?;
    let is_missing = if inference.takes_all {
        Some("input_map")
    } else {
        let mut outputs = inference.tasks.iter().flat_map(|task| &task.outputs);
        outputs
            .any(|output| output.part.is_none())
            .then_some("output_map")
    };
    if let Some(map) = is_missing {
        return Err(IndexError::illegal_argument(format!(
            "Please provide at least one non-empty {map} or optional_{map} for ML Inference Search Request Processor"
        )));
    }
    Ok(Box::new(Infers {
        inference,
        template,
    }))
}

/// Whether `target` is in `ext`, where a processor may put what was not there.
fn is_extra(target: &str) -> bool {
    target.starts_with("ext.") || target.starts_with("$.ext.")
}

impl Step for Infers {
    fn run(&self, body: &mut Map<String, Value>, state: &mut State) -> Result<(), IndexError> {
        let mut search = Value::Object(body.clone());
        if let Some(query) = search.get_mut("query") {
            write_out(query);
        }
        if let Some(path) = self.missing(&search) {
            return if self.inference.ignore_missing {
                Ok(())
            } else {
                Err(IndexError::illegal_argument(format!(
                    "cannot find field: {path} in query string: {search}"
                )))
            };
        }
        let tasks = &self.inference.tasks;
        let payloads = tasks.iter().map(|task| self.payload(&search, task));
        let payloads: Vec<String> = payloads.collect::<Result<_, _>>()?;
        let Some(answers) = self.inference.answers(&mut state.models, &payloads)? else {
            return Ok(());
        };
        let mut said: Vec<(&Output, Value)> = Vec::new();
        for (task, answer) in tasks.iter().zip(&answers) {
            for output in &task.outputs {
                said.push((output, self.inference.value(answer, output)?));
            }
        }
        if self.template.is_none() {
            for (output, value) in &said {
                state.keep(&output.target, value)?;
            }
        }
        *body = match &self.template {
            Some(template) => filled(template, said)?,
            None => changed(search, said),
        };
        Ok(())
    }

    fn asks_model(&self) -> bool {
        true
    }
}

impl Infers {
    /// The first path that has to be in `search` and is not.
    fn missing(&self, search: &Value) -> Option<&str> {
        let is_there = |path: &Path| path.read(search).is_some_and(|found| !found.is_null());
        let tasks = &self.inference.tasks;
        let mut inputs = tasks.iter().flat_map(|task| &task.inputs);
        let input = inputs.find(|input| input.is_required && !is_there(&input.path));
        if let Some(input) = input {
            return Some(&input.written);
        }
        if self.template.is_some() {
            return None;
        }
        let mut outputs = tasks.iter().flat_map(|task| &task.outputs);
        let output = outputs.find(|output| {
            let target = &output.target;
            let is_in_query = target.starts_with("query.") || target.starts_with("$.query.");
            let is_missing = || !Path::parse(target).is_ok_and(|path| is_there(&path));
            output.is_required && is_in_query && is_missing()
        });
        output.map(|output| output.target.as_str())
    }

    fn payload(&self, search: &Value, task: &Task) -> Result<String, IndexError> {
        let inputs = task.inputs.iter().filter_map(|input| {
            let value = input.path.read(search).filter(|value| !value.is_null())?;
            Some((input.name.clone(), text(&value)))
        });
        self.inference.payload(inputs.collect())
    }
}

/// `search` with what the model `said`, where it has a place for that.
fn changed(mut search: Value, said: Vec<(&Output, Value)>) -> Map<String, Value> {
    for (output, value) in said {
        let Ok(path) = Path::parse(&output.target) else {
            continue;
        };
        if is_extra(&output.target) {
            path.make(&mut search);
        }
        path.set(&mut search, &value);
    }
    match search {
        Value::Object(search) => search,
        _ => Map::new(),
    }
}

/// The search that `template` makes of what the model `said`.
fn filled(template: &str, said: Vec<(&Output, Value)>) -> Result<Map<String, Value>, IndexError> {
    let values = said.into_iter().map(|(output, value)| {
        let written = match &value {
            Value::Object(_) => value.to_string(),
            other => java::to_string(other),
        };
        (output.target.clone(), written)
    });
    let values: BTreeMap<String, String> = values.collect();
    let search = template::fill_from(template, "${", &values).map_err(from_refusal)?;
    let search = request::body(search.as_bytes())?.map(|search| search.to_value());
    match search {
        Some(Value::Object(search)) => Ok(search),
        _ => Ok(Map::new()),
    }
}

#[cfg(test)]
mod tests;
