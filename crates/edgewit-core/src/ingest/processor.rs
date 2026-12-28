//! Processors: one step of a pipeline, with the options every processor has (`tag`, `description`,
//! `ignore_failure`, `on_failure`), run the way OpenSearch's `CompoundProcessor` runs them. `if` takes a Painless
//! script, which Edgewit does not run, so it is refused.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/index-processors/>

mod case;
mod chunker;
mod community;
mod convert;
mod csv;
mod date;
mod date_index;
mod dissect;
mod feature;
mod fields;
mod fingerprint;
mod flow;
mod foreach;
mod geoip;
mod grok;
mod html;
mod ip2geo;
mod json;
mod kv;
pub(crate) mod list;
mod ml_inference;
mod routing;
mod set;
mod sparse_encoding;
mod split_document;
pub(crate) mod text;
mod text_chunking;
mod text_embedding;
mod texts;
mod user_agent;

pub use self::ip2geo::wrong_name as wrong_datasource_name;

use std::{fmt::Debug, sync::Arc};

use edgewit_neural_stats::usage::{self, Usage};
use serde_json::{Map, Value};

use super::{Pipeline, config::Config, document::Document, geo::Databases, java, models::Models};
use crate::error::{ErrorKind, IndexError};

/// What a document does after a processor.
#[derive(Debug, Clone, PartialEq)]
pub enum Flow {
    /// Goes on to the next processor.
    Continue,
    /// Is dropped: it is not indexed.
    Drop,
    /// Is replaced by these, which are done with the processors that ran. Dropped ones are not among them.
    Split(Vec<Document>),
}

impl Flow {
    /// The documents it was split into.
    pub fn parts(&mut self) -> &mut [Document] {
        match self {
            Self::Split(parts) => parts,
            _ => &mut [],
        }
    }
}

/// What a processor does to a document.
pub trait Step: Debug + Send + Sync {
    /// Runs on `doc`.
    ///
    /// # Errors
    ///
    /// The processor's failure, which `ignore_failure` or `on_failure` may handle.
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError>;
}

/// One configured processor.
#[derive(Debug)]
pub struct Processor {
    kind: String,
    tag: Option<String>,
    description: Option<String>,
    ignore_failure: bool,
    on_failure: Vec<Processor>,
    /// What a run of it is counted as.
    usage: Vec<Usage>,
    step: Box<dyn Step>,
}

/// How a processor ended, as a verbose `_simulate` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Success,
    Error(IndexError),
    ErrorIgnored(IndexError),
    Dropped,
}

/// One entry of a verbose `_simulate`.
#[derive(Debug, Clone)]
pub struct Trace {
    pub kind: String,
    pub tag: Option<String>,
    pub description: Option<String>,
    pub status: Status,
    /// The document after the processor; `None` for a processor that wrote no document.
    pub doc: Option<Document>,
}

/// What processors run with: the stored pipelines, the pipelines running, and the verbose trace.
pub struct Env<'a> {
    /// The stored pipeline with an id.
    pub pipelines: &'a dyn Fn(&str) -> Option<Arc<Pipeline>>,
    /// The ids of the pipelines running, outermost first, to find a cycle.
    pub running: Vec<String>,
    /// Each processor's result, when a verbose `_simulate` asks for it.
    pub trace: Option<Vec<Trace>>,
    /// How much the document may still be split into.
    pub room: Room,
    /// What models say, for the processors that ask them.
    pub models: Option<&'a mut Models>,
    /// The index that the document goes to; `None` where nothing is written.
    pub target: Option<&'a dyn Target>,
    /// Where the processors that ran are counted.
    pub used: Option<&'a mut Vec<Usage>>,
}

/// What processors ask of the index that a document goes to.
pub trait Target {
    /// The source of the document `id` of `index`, as it is now.
    fn stored(&self, index: &str, id: &str, routing: Option<&str>) -> Option<Map<String, Value>>;

    /// The most words that `index` lets a text be cut into.
    fn max_tokens(&self, index: &str) -> usize;
}

/// How much one document may be split into: a small one with a long list could otherwise fill the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub documents: usize,
    pub bytes: usize,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            documents: 10_000,
            bytes: 64 << 20,
        }
    }
}

impl<'a> Env<'a> {
    /// For one document, with the stored `pipelines`.
    #[must_use]
    pub fn new(pipelines: &'a dyn Fn(&str) -> Option<Arc<Pipeline>>) -> Self {
        Self {
            pipelines,
            running: Vec::new(),
            trace: None,
            room: Room::default(),
            models: None,
            target: None,
            used: None,
        }
    }

    /// What models say, for a processor that has to ask them.
    ///
    /// # Errors
    ///
    /// Nobody asks them for whoever runs the processor.
    fn models(&mut self) -> Result<&mut Models, IndexError> {
        self.models.as_deref_mut().ok_or_else(|| {
            let why = "no model can be asked here";
            IndexError::of(ErrorKind::IllegalStateException, why)
        })
    }

    fn record(&mut self, processor: &Processor, status: Status, doc: Option<&Document>) {
        if let Some(trace) = &mut self.trace {
            trace.push(Trace {
                kind: processor.kind.clone(),
                tag: processor.tag.clone(),
                description: processor.description.clone(),
                status,
                doc: doc.cloned(),
            });
        }
    }
}

impl Processor {
    /// How many processors it is, with those of its `on_failure`.
    pub(super) fn count(&self) -> usize {
        1 + self.on_failure.iter().map(Self::count).sum::<usize>()
    }
}

/// The `_ingest` fields set while `on_failure` processors run.
const FAILURE_FIELDS: [&str; 3] = [
    "on_failure_message",
    "on_failure_processor_type",
    "on_failure_processor_tag",
];

/// A failure no processor handled, with the type and tag of the processor that failed, which a pipeline's own
/// `on_failure` processors see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub error: IndexError,
    pub kind: String,
    pub tag: Option<String>,
}

/// Runs `processors` on `doc` in order. When one splits it, the rest run on each of the documents it becomes. What
/// neither `ignore_failure` nor `on_failure` handles goes to `handlers`, which end the run of that document.
///
/// # Errors
///
/// The first failure without a handler. One of a document's parts fails the document.
pub fn run_all(
    processors: &[Processor],
    handlers: &[Processor],
    doc: &mut Document,
    env: &mut Env<'_>,
) -> Result<Flow, Box<Failure>> {
    match run_until_split(processors, doc, env) {
        Ok((Flow::Split(parts), rest)) => {
            let mut done = Vec::with_capacity(parts.len());
            for mut part in parts {
                match run_all(rest, handlers, &mut part, env)? {
                    Flow::Continue => done.push(part),
                    Flow::Drop => {}
                    Flow::Split(parts) => done.extend(parts),
                }
            }
            Ok(Flow::Split(done))
        }
        Ok((flow, _)) => Ok(flow),
        Err(failure) if handlers.is_empty() => Err(failure),
        Err(failure) => handle(handlers, &failure, doc, env),
    }
}

/// Runs `processors` on `doc` until one splits or drops it, or none is left. Returns also those that did not run.
fn run_until_split<'p>(
    processors: &'p [Processor],
    doc: &mut Document,
    env: &mut Env<'_>,
) -> Result<(Flow, &'p [Processor]), Box<Failure>> {
    let mut rest = processors.iter();
    while let Some(processor) = rest.next() {
        // A `pipeline` processor shows before the processors of the pipeline it runs, without a document.
        if processor.kind == "pipeline" {
            env.record(processor, Status::Success, None);
        }
        if let Some(used) = &mut env.used {
            used.extend(&processor.usage);
        }
        let flow = match processor.step.run(doc, env) {
            Ok(flow) => {
                match &flow {
                    Flow::Drop => env.record(processor, Status::Dropped, None),
                    _ if processor.kind == "pipeline" => {}
                    Flow::Continue => env.record(processor, Status::Success, Some(doc)),
                    Flow::Split(_) => env.record(processor, Status::Success, None),
                }
                flow
            }
            Err(error) if processor.ignore_failure => {
                env.record(processor, Status::ErrorIgnored(error), Some(doc));
                continue;
            }
            Err(error) => {
                env.record(processor, Status::Error(error.clone()), None);
                let failure = Box::new(Failure {
                    error,
                    kind: processor.kind.clone(),
                    tag: processor.tag.clone(),
                });
                if processor.on_failure.is_empty() {
                    return Err(failure);
                }
                handle(&processor.on_failure, &failure, doc, env)?
            }
        };
        if flow != Flow::Continue {
            return Ok((flow, rest.as_slice()));
        }
    }
    Ok((Flow::Continue, &[]))
}

/// Runs the `on_failure` processors `handlers` for `failure`, with the failure's `_ingest` fields set while they
/// run.
///
/// # Errors
///
/// The handlers' own failure.
pub fn handle(
    handlers: &[Processor],
    failure: &Failure,
    doc: &mut Document,
    env: &mut Env<'_>,
) -> Result<Flow, Box<Failure>> {
    let saved: Vec<Option<Value>> = FAILURE_FIELDS
        .iter()
        .map(|field| doc.ingest().get(*field).cloned())
        .collect();
    let ingest = doc.ingest_mut();
    ingest.insert(
        FAILURE_FIELDS[0].into(),
        failure.error.reason.clone().into(),
    );
    ingest.insert(FAILURE_FIELDS[1].into(), failure.kind.clone().into());
    ingest.insert(
        FAILURE_FIELDS[2].into(),
        failure.tag.clone().map_or(Value::Null, Value::from),
    );
    let mut flow = run_all(handlers, &[], doc, env)?;
    for (field, value) in FAILURE_FIELDS.iter().zip(saved) {
        set_back(field, value.as_ref(), doc, flow.parts());
    }
    Ok(flow)
}

/// Gives the `_ingest` field `field` its earlier `value` again, in `doc` and in the `parts` it was split into.
pub(super) fn set_back(
    field: &str,
    value: Option<&Value>,
    doc: &mut Document,
    parts: &mut [Document],
) {
    for doc in std::iter::once(doc).chain(parts) {
        match value {
            Some(value) => doc.ingest_mut().insert(field.to_owned(), value.clone()),
            None => doc.ingest_mut().remove(field),
        };
    }
}

/// Parses a list of processors, `[{"<type>": {options}}, ...]`, from the option `name`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for anything that is not a list of processors.
pub fn parse_list(
    value: &Value,
    name: &str,
    databases: &Databases,
) -> Result<Vec<Processor>, IndexError> {
    let Value::Array(items) = value else {
        return Err(IndexError::parse(format!(
            "[{name}] property isn't a list, but of type [{}]",
            java::type_name(value)
        ))
        .with_metadata("property_name", name));
    };
    let mut processors = Vec::new();
    for item in items {
        let Value::Object(map) = item else {
            return Err(IndexError::parse(format!(
                "[{name}] property isn't a list of maps, but of type [{}]",
                java::type_name(item)
            ))
            .with_metadata("property_name", name));
        };
        for (kind, options) in map {
            processors.push(parse(kind, options, databases)?);
        }
    }
    Ok(processors)
}

/// Parses the processor `kind` with `options`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an unknown type or wrong options, and a 400 for what Edgewit does not support.
pub fn parse(kind: &str, options: &Value, databases: &Databases) -> Result<Processor, IndexError> {
    let map: Map<String, Value> = match options {
        Value::Object(map) => map.clone(),
        // `{"drop": null}` and the like have no options.
        Value::Null => Map::new(),
        other => {
            return Err(IndexError::parse(format!(
                "processor [{kind}] options isn't a map, but of type [{}]",
                java::type_name(other)
            ))
            .with_metadata("processor_type", kind));
        }
    };
    let usage = usage::ingest(kind, &map);
    let tag = map.get("tag").and_then(Value::as_str).map(str::to_owned);
    let mut config = Config::new(kind, tag, map);
    let tag = config.opt_string("tag")?;
    let description = config.opt_string("description")?;
    if config.take("if").is_some() {
        return Err(config.error(
            Some("if"),
            "[if] conditions are Painless scripts, which are not supported by Edgewit",
        ));
    }
    let ignore_failure = config.boolean("ignore_failure", false)?;
    let on_failure = match config.take("on_failure") {
        None => Vec::new(),
        Some(value) => {
            let handlers = parse_list(&value, "on_failure", databases)?;
            if handlers.is_empty() {
                return Err(config.error(
                    Some("on_failure"),
                    "[on_failure] processors list cannot be empty",
                ));
            }
            handlers
        }
    };
    let step = step(&mut config, databases)?;
    config.finish()?;
    Ok(Processor {
        kind: kind.to_owned(),
        tag,
        description,
        ignore_failure,
        on_failure,
        usage,
        step,
    })
}

/// The step of the processor type `config.kind()`, from its own options.
fn step(config: &mut Config, databases: &Databases) -> Result<Box<dyn Step>, IndexError> {
    Ok(match config.kind() {
        "set" => set::set(config)?,
        "append" => set::append(config)?,
        "remove" => fields::remove(config)?,
        "remove_by_pattern" => fields::remove_by_pattern(config)?,
        "rename" => fields::rename(config)?,
        "copy" => fields::copy(config)?,
        "geojson-feature" => feature::feature(config)?,
        "dot_expander" => fields::dot_expander(config)?,
        "lowercase" | "uppercase" | "trim" | "urldecode" => case::parse(config)?,
        "convert" => convert::convert(config)?,
        "bytes" => convert::bytes(config)?,
        "split" => list::split(config)?,
        "split_to_fields" => list::split_to_fields(config)?,
        "join" => list::join(config)?,
        "sort" => list::sort(config)?,
        "gsub" => text::gsub(config)?,
        "json" => json::parse(config)?,
        "date" => date::parse(config)?,
        "drop" => flow::drop(config),
        "fail" => flow::fail(config)?,
        "pipeline" => flow::pipeline(config)?,
        "foreach" => foreach::parse(config, databases)?,
        "grok" => grok::parse(config)?,
        "dissect" => dissect::parse(config)?,
        "kv" => kv::parse(config)?,
        "csv" => csv::parse(config)?,
        "html_strip" => html::parse(config)?,
        "fingerprint" => fingerprint::parse(config)?,
        "community_id" => community::parse(config)?,
        "date_index_name" => date_index::parse(config)?,
        "user_agent" => user_agent::parse(config)?,
        "geoip" => geoip::parse(config, databases)?,
        "ip2geo" => ip2geo::parse(config)?,
        "hierarchical_routing" => routing::hierarchical(config)?,
        "acl_routing" => routing::acl(config)?,
        "temporal_routing" => routing::temporal(config)?,
        "split_document" => split_document::parse(config)?,
        "text_chunking" => text_chunking::parse(config)?,
        "sparse_encoding" => sparse_encoding::parse(config)?,
        "ml_inference" => ml_inference::parse(config)?,
        "text_embedding" => text_embedding::parse(config)?,
        "script" => {
            return Err(config.error(
                None,
                "the [script] processor runs Painless scripts, which are not supported by Edgewit",
            ));
        }
        kind if SUPPORTED_ELSEWHERE.contains(&kind) => {
            return Err(config.error(
                None,
                format!("the [{kind}] processor is not supported by Edgewit"),
            ));
        }
        kind => {
            return Err(config.error(None, format!("No processor type exists with name [{kind}]")));
        }
    })
}

/// Processor types OpenSearch 3.10 has that Edgewit does not run.
const SUPPORTED_ELSEWHERE: &[&str] = &["text_image_embedding"];

#[cfg(test)]
pub(super) mod tests;
