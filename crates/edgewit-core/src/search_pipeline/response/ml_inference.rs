//! `ml_inference` after a search (ADR 0345): sends fields of the hits, and parts of the search, to a model, and puts what
//! it says into the hits or into the `ext` of the answer.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/ml-inference-search-response/>

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{Context, Step, hits, remade};
use crate::{
    error::IndexError,
    inference::{Inference, Input, Task, text},
    ingest::config::Config,
    search_pipeline::long::write_out,
};

/// What begins the name of a value that goes to the answer's `ext`.
const EXTRA: &str = "ext.ml_inference";

#[derive(Debug)]
struct Infers {
    inference: Inference,
    /// Whether a field that is there gets another value.
    replaces: bool,
    /// Whether the model is asked about each hit on its own.
    is_each: bool,
}

/// Parses `ml_inference`.
///
/// # Errors
///
/// Those of [`Inference::parse`], and OpenSearch's refusal to put into `ext` what is said of each hit.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let replaces = config.boolean("override", false)?;
    let is_each = config.boolean("one_to_one", false)?;
    let inference = Inference::parse(config, true)?;
    let mut outputs = inference.tasks.iter().flat_map(|task| &task.outputs);
    if is_each && outputs.any(|output| output.target.starts_with(EXTRA)) {
        return Err(IndexError::illegal_argument(
            "Write model response to search extension does not support when one_to_one is true.",
        ));
    }
    Ok(Box::new(Infers {
        inference,
        replaces,
        is_each,
    }))
}

/// A question about some hits.
struct Asked<'a> {
    task: &'a Task,
    /// Where in the answer the hits are that it is about.
    about: Vec<usize>,
    payload: String,
}

impl Step for Infers {
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError> {
        let hits = hits(answer);
        if hits.is_empty() {
            return Ok(());
        }
        let mut search = Value::Object(context.search.clone());
        if let Some(query) = search.get_mut("query") {
            write_out(query);
        }
        let groups: Vec<Vec<usize>> = if self.is_each {
            (0..hits.len()).map(|at| vec![at]).collect()
        } else {
            vec![(0..hits.len()).collect()]
        };
        let mut asked = Vec::new();
        for group in &groups {
            for task in &self.inference.tasks {
                asked.push(self.asked(task, group, (hits, &search))?);
            }
        }
        let payloads: Vec<String> = asked
            .iter_mut()
            .map(|asked| std::mem::take(&mut asked.payload))
            .collect();
        let Some(answers) = self.inference.answers(context.models, &payloads)? else {
            return Ok(());
        };
        let mut extra = Map::new();
        let mut made: Vec<(usize, &str, Value)> = Vec::new();
        for (Asked { task, about, .. }, said) in asked.iter().zip(&answers) {
            // Where there is no `_source`, there is no place for anything.
            let mut shown = about.iter().filter(|at| hits[**at]["_source"].is_object());
            if shown.next().is_none() {
                continue;
            }
            for output in &task.outputs {
                let value = self.inference.value(said, output)?;
                if let Some(name) = output.target.strip_prefix(EXTRA) {
                    let name = name.strip_prefix('.').unwrap_or(&output.target);
                    extra.insert(name.to_owned(), value);
                    continue;
                }
                let values = match value {
                    Value::Array(values) if !self.is_each && values.len() == about.len() => values,
                    value => vec![value; about.len()],
                };
                let values = about.iter().zip(values);
                made.extend(values.map(|(at, value)| (*at, output.target.as_str(), value)));
            }
        }
        self.put(hits, made);
        if !extra.is_empty() {
            let known = answer.pointer_mut("/ext/ml_inference");
            match known.and_then(Value::as_object_mut) {
                Some(known) => known.extend(extra),
                None => answer["ext"] = json!({"ml_inference": extra}),
            }
        }
        if self.is_each {
            remade(answer);
        }
        Ok(())
    }
}

impl Infers {
    /// Puts what the model `made` into `hits`: for each value where its hit is, and the name of its field.
    fn put(&self, hits: &mut [Value], made: Vec<(usize, &str, Value)>) {
        let is_open = |(at, field, _): &(usize, &str, Value)| {
            self.replaces || hits[*at]["_source"].get(field).is_none()
        };
        let made: Vec<_> = made.into_iter().filter(is_open).collect();
        for (at, field, value) in made {
            if let Value::Object(source) = &mut hits[at]["_source"] {
                source.insert(field.to_owned(), value);
            }
        }
    }

    /// What `task` asks about the hits of `group`, of all the `hits` that `search` found.
    fn asked<'a>(
        &self,
        task: &'a Task,
        group: &[usize],
        (hits, search): (&[Value], &Value),
    ) -> Result<Asked<'a>, IndexError> {
        let written = || {
            let names = task.inputs.iter().map(|input| input.written.as_str());
            names.collect::<Vec<_>>().join(", ")
        };
        let (of_search, of_hits): (Vec<&Input>, Vec<&Input>) =
            task.inputs.iter().partition(|input| input.is_in_search);
        let mut inputs: BTreeMap<String, Value> = BTreeMap::new();
        for input in of_search {
            let found = input.path.read(search).filter(|found| !found.is_null());
            let name = input.written.replacen("_request.", "", 1);
            match found {
                Some(found) => {
                    inputs.insert(input.name.clone(), found);
                }
                None if self.inference.ignore_missing
                    || self.inference.config.contains_key(&name) => {}
                None => {
                    return Err(IndexError::illegal_argument(format!(
                        "Missing required input field in query body. input_map: [{}], query body:{search}",
                        written()
                    )));
                }
            }
        }
        let mut about = Vec::new();
        for at in group {
            let hit = &hits[*at];
            let source = &hit["_source"];
            let of_hit: Vec<(&Input, Option<Value>)> = of_hits
                .iter()
                .map(|input| (*input, read(input, source)))
                .collect();
            let is_missing = |(input, value): &(&Input, Option<Value>)| {
                let is_given = self.inference.config.contains_key(&input.written);
                input.is_required && value.is_none() && !is_given
            };
            if of_hit.iter().any(is_missing) {
                if self.inference.ignore_missing {
                    continue;
                }
                return Err(IndexError::illegal_argument(format!(
                    "cannot find all required input fields: [{}] in hit:{hit} and query body:{search}",
                    written()
                )));
            }
            about.push(*at);
            let of_hit = of_hit
                .into_iter()
                .filter_map(|(input, value)| Some((input.name.as_str(), value?)));
            for (name, value) in of_hit {
                self.add(&mut inputs, name, value);
            }
            if self.inference.takes_all {
                for (name, value) in source.as_object().into_iter().flatten() {
                    self.add(&mut inputs, name, value.clone());
                }
            }
        }
        let inputs = inputs
            .into_iter()
            .map(|(name, value)| (name, text(&value)))
            .collect();
        Ok(Asked {
            task,
            about,
            payload: self.inference.payload(inputs)?,
        })
    }

    /// Adds `value`, that of one hit, to what goes to the model as `name`.
    fn add(&self, inputs: &mut BTreeMap<String, Value>, name: &str, value: Value) {
        if self.is_each {
            inputs.insert(name.to_owned(), value);
            return;
        }
        let list = inputs.entry(name.to_owned()).or_insert_with(|| json!([]));
        if let Value::Array(list) = list {
            list.push(value);
        }
    }
}

/// What `source` has for `input`.
fn read(input: &Input, source: &Value) -> Option<Value> {
    let found = input.path.read_or_null(source);
    found.filter(|found| !found.is_null())
}

#[cfg(test)]
mod tests;
