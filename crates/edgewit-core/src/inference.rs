//! What the three `ml_inference` processors have in common (ADR 0345): which values go to a model under which names, how
//! that becomes the body of a `_predict`, and what of the answer goes where.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ml-inference/>

mod answer;

use std::collections::BTreeMap;

use edgewit_ml::{Refusal, jsonpath::Path, template};
use serde_json::{Map, Value, json};

use crate::{
    error::{ErrorKind, IndexError},
    ingest::{
        config::Config,
        java,
        models::{Models, Wish},
    },
};

/// The function of a model behind a connector.
const REMOTE: &str = "remote";

/// What a model behind a connector is asked by a processor without `model_input`.
const REMOTE_INPUT: &str = r#"{ "parameters": ${ml_inference.parameters} }"#;

/// What begins the path of a value in the search, not in a hit.
const REQUEST: &str = "_request.";

/// Where the whole answer goes when the processor does not say.
const WHOLE: &str = "inference_results";

type Texts = BTreeMap<String, String>;

/// A value that goes to the model.
#[derive(Debug)]
pub struct Input {
    /// Its name there.
    pub name: String,
    /// Its path, as the processor has it.
    pub written: String,
    /// The path; of one in the search, what follows `_request.`.
    pub path: Path,
    pub is_in_search: bool,
    pub is_required: bool,
}

/// A part of the answer that goes somewhere.
#[derive(Debug)]
pub struct Output {
    pub target: String,
    /// The part; `None` for all of it, which goes to a field of its own.
    pub part: Option<String>,
    pub is_required: bool,
}

/// One question to the model.
#[derive(Debug)]
pub struct Task {
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
}

/// How a processor asks its model.
#[derive(Debug)]
pub struct Inference {
    model: String,
    function: String,
    /// What always goes to the model.
    pub config: Texts,
    input: String,
    pub tasks: Vec<Task>,
    /// Whether everything goes to the model, by its own name.
    pub takes_all: bool,
    pub ignore_missing: bool,
    /// Whether paths begin at the whole answer of `_predict`.
    is_full: bool,
}

/// The lists of a processor that say what goes where.
struct Maps {
    required: Option<Vec<Texts>>,
    optional: Vec<Texts>,
}

impl Maps {
    fn read(config: &mut Config, name: &str, has_optional: bool) -> Result<Self, IndexError> {
        let required = texts(config, name)?;
        let optional = if has_optional {
            texts(config, &format!("optional_{name}"))?
        } else {
            None
        };
        Ok(Self {
            required,
            optional: optional.unwrap_or_default(),
        })
    }

    fn len(&self) -> usize {
        let required = self.required.as_ref().map_or(0, Vec::len);
        required.max(self.optional.len())
    }

    /// The names and the paths of the question `at`, and whether each has to be there.
    fn of(&self, at: usize) -> impl Iterator<Item = (&String, &String, bool)> {
        let required = self.required.iter().flatten().nth(at).into_iter().flatten();
        let optional = self.optional.get(at).into_iter().flatten();
        required
            .map(|(name, path)| (name, path, true))
            .chain(optional.map(|(name, path)| (name, path, false)))
    }
}

/// The list `name` of objects with text.
fn texts(config: &mut Config, name: &str) -> Result<Option<Vec<Texts>>, IndexError> {
    let maps = match config.take(name) {
        None => return Ok(None),
        Some(Value::Array(maps)) => maps,
        Some(other) => {
            let kind = java::type_name(&other);
            let reason = format!("[{name}] property isn't a list, but of type [{kind}]");
            return Err(config.error(Some(name), reason));
        }
    };
    let read = maps.into_iter().map(serde_json::from_value::<Texts>);
    read.collect::<Result<_, _>>().map(Some).map_err(|_| {
        let reason = format!("[{name}] must be a list of objects whose values are text");
        config.error(Some(name), reason)
    })
}

/// OpenSearch's refusal of a processor for an ingest pipeline or for a search pipeline, which it words differently.
fn refused(config: &Config, is_search: bool, reason: &str) -> IndexError {
    if is_search {
        IndexError::illegal_argument(reason)
    } else {
        config.failure(reason)
    }
}

/// `refusal` as an error of the engine.
pub fn from_refusal(refusal: Refusal) -> IndexError {
    IndexError::illegal_argument(refusal.reason)
}

impl Inference {
    /// Reads the options that all three processors have; `is_search` for those of search pipelines, which know optional
    /// maps too.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for an option of a wrong type, and its refusals of options that do not go together.
    pub fn parse(config: &mut Config, is_search: bool) -> Result<Self, IndexError> {
        let model = config.string("model_id")?;
        let given = config.opt_map("model_config")?.unwrap_or_default();
        let given = given
            .iter()
            .map(|(name, value)| (name.clone(), text(value)));
        let given: Texts = given.collect();
        let inputs = Maps::read(config, "input_map", is_search)?;
        let outputs = Maps::read(config, "output_map", is_search)?;
        let most = config.int("max_prediction_tasks", 10)?;
        let ignore_missing = config.boolean("ignore_missing", false)?;
        let function = config.opt_string("function_name")?;
        let function = function.unwrap_or_else(|| REMOTE.to_owned()).to_lowercase();
        let is_remote = function == REMOTE;
        let input = match config.opt_string("model_input")? {
            Some(input) => input,
            None if is_remote => REMOTE_INPUT.to_owned(),
            None => {
                return Err(refused(
                    config,
                    is_search,
                    "Please provide model input when using a local model in ML Inference Processor",
                ));
            }
        };
        let is_full = config.boolean("full_response_path", !is_remote)?;
        let (asked, told) = (inputs.len(), outputs.len());
        if i32::try_from(asked).is_ok_and(|asked| asked > most) {
            let maps = if is_search {
                "input_map or optional_input_map"
            } else {
                "input_map"
            };
            let reason = format!(
                "The number of prediction task setting in this process is {asked}. It exceeds the max_prediction_tasks of \
                 {most}. Please reduce the size of {maps} or increase max_prediction_tasks."
            );
            return Err(refused(config, is_search, &reason));
        }
        let mistake = if is_search {
            (asked > 0 && told > 0 && asked != told).then(|| format!(
                "when output_maps/optional_output_maps and input_maps/optional_input_maps are provided, their length needs \
                 to match. The input is in length of {asked}, while output_maps is in the length of {told}. Please adjust \
                 mappings."
            ))
        } else {
            let both = inputs.required.is_some() && outputs.required.is_some();
            (both && asked != told).then(|| {
                "The length of output_map and the length of input_map do no match.".to_owned()
            })
        };
        if let Some(mistake) = mistake {
            return Err(refused(config, is_search, &mistake));
        }
        let tasks = (0..asked.max(1)).map(|at| {
            Ok(Task {
                inputs: inputs.of(at).map(read_input).collect::<Result<_, _>>()?,
                outputs: read_outputs(&outputs, at),
            })
        });
        let tasks: Result<_, IndexError> = tasks.collect();
        Ok(Self {
            model,
            function,
            config: given,
            input,
            tasks: tasks?,
            takes_all: asked == 0,
            ignore_missing,
            is_full,
        })
    }

    /// The body of the `_predict` that gives the model `inputs`.
    ///
    /// # Errors
    ///
    /// The template does not make an object of them.
    pub fn payload(&self, inputs: Texts) -> Result<String, IndexError> {
        let own = inputs
            .iter()
            .filter(|(name, _)| !self.config.contains_key(*name));
        let own: Texts = own
            .map(|(name, text)| (name.clone(), text.clone()))
            .collect();
        let mut all = self.config.clone();
        all.extend(inputs);
        let all = if self.function == REMOTE {
            Texts::from([("parameters".to_owned(), json!(all).to_string())])
        } else {
            all
        };
        let filled = template::fill(&self.input, "model_config", &self.config)
            .and_then(|filled| template::fill(&filled, "input_map", &own))
            .and_then(|filled| template::fill(&filled, "ml_inference", &all))
            .map_err(from_refusal)?;
        match serde_json::from_str::<Value>(&filled) {
            Ok(Value::Object(_) | Value::Array(_)) => Ok(filled),
            _ => Err(IndexError::illegal_argument(format!(
                "Invalid payload: {filled}"
            ))),
        }
    }

    /// What the model says to each of `payloads`; `None` when it was not asked yet, which it then will be.
    ///
    /// # Errors
    ///
    /// The model cannot be asked, or refuses.
    pub fn answers(
        &self,
        models: &mut Models,
        payloads: &[String],
    ) -> Result<Option<Vec<Value>>, IndexError> {
        let payloads: Vec<&str> = payloads.iter().map(String::as_str).collect();
        let wish = Wish::Answer(self.function.clone());
        models.answers(&self.model, wish, &payloads, 1)
    }

    /// What `output` takes of `answer`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `runtime_exception` when it is not there, unless what is missing is ignored.
    pub fn value(&self, answer: &Value, output: &Output) -> Result<Value, IndexError> {
        answer::read(
            answer,
            output.part.as_deref(),
            (self.is_full, self.ignore_missing),
        )
    }
}

fn read_input((name, written, is_required): (&String, &String, bool)) -> Result<Input, IndexError> {
    let is_in_search = ["", "$."].iter().any(|start| {
        let rest = written.strip_prefix(start);
        rest.is_some_and(|rest| rest.starts_with(REQUEST))
    });
    let path = if is_in_search {
        written.replacen(REQUEST, "", 1)
    } else {
        written.clone()
    };
    Ok(Input {
        name: name.clone(),
        written: written.clone(),
        path: Path::parse(&path).map_err(from_refusal)?,
        is_in_search,
        is_required,
    })
}

/// Where the answer to the question `at` goes.
fn read_outputs(maps: &Maps, at: usize) -> Vec<Output> {
    if maps.required.is_none() && maps.optional.is_empty() {
        return vec![Output {
            target: WHOLE.to_owned(),
            part: None,
            is_required: false,
        }];
    }
    let outputs = maps.of(at).map(|(target, part, is_required)| Output {
        target: target.clone(),
        part: Some(part.clone()),
        is_required,
    });
    outputs.collect()
}

/// `value` as a model gets it: text as it is, anything else as JSON.
#[must_use]
pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Every value in `fields`, by its name.
#[must_use]
pub fn all(fields: &Map<String, Value>) -> Texts {
    let fields = fields.iter();
    fields
        .map(|(name, value)| (name.clone(), text(value)))
        .collect()
}

/// A Java `RuntimeException`.
fn runtime(reason: String) -> IndexError {
    IndexError::of(ErrorKind::RuntimeException, reason)
}

#[cfg(test)]
pub(crate) mod tests;
