//! Processors: one step of a pipeline, with the options every processor has (`tag`, `description`,
//! `ignore_failure`, `on_failure`), run the way OpenSearch's `CompoundProcessor` runs them. `if` takes a Painless
//! script ([`script::Condition`]).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/index-processors/>

mod case;
pub mod chunker;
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
mod reading;
mod routing;
pub(crate) mod script;
mod set;
mod sparse_encoding;
mod split_document;
pub(crate) mod text;
mod text_chunking;
pub(super) mod text_embedding;
mod text_image_embedding;
mod texts;
mod user_agent;

pub use self::ip2geo::wrong_name as wrong_datasource_name;
pub(super) use self::reading::parse_list;
pub use self::{case::url_decode, convert::byte_size, json::read as read_json};

use std::{fmt::Debug, sync::Arc, time::Instant};

use edgewit_neural_stats::usage::Usage;
use serde_json::{Map, Value, json};

use self::script::Condition;
use super::{
    Pipeline,
    counts::{Ended, Operation},
    document::Document,
    models::Models,
};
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
    /// What `_nodes/stats` calls it.
    name: String,
    /// Its runs.
    counted: Arc<Operation>,
    tag: Option<String>,
    description: Option<String>,
    /// Its `if`.
    condition: Option<Condition>,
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
    /// Its `if` did not hold.
    Skipped,
}

/// One entry of a verbose `_simulate`.
#[derive(Debug, Clone)]
pub struct Trace {
    pub kind: String,
    pub tag: Option<String>,
    pub description: Option<String>,
    pub status: Status,
    /// The script of its `if`, and what that said.
    pub condition: Option<(String, bool)>,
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
    /// The first failure of an `if` while a trace is kept, which ends a verbose `_simulate`.
    pub aborted: Option<IndexError>,
    /// How much the document may still be split into.
    pub room: Room,
    /// What models say, for the processors that ask them.
    pub models: Option<&'a mut Models>,
    /// The index that the document goes to; `None` where nothing is written.
    pub target: Option<&'a dyn Target>,
    /// Where the processors that ran are counted.
    pub used: Option<&'a mut Vec<Usage>>,
    /// Where the pipelines and processors that ended are kept, to be counted.
    pub ended: Option<&'a mut Vec<Ended>>,
}

/// What processors ask of the index that a document goes to.
pub trait Target {
    /// The source of the document `id` of `index`, as it is now.
    fn stored(&self, index: &str, id: &str, routing: Option<&str>) -> Option<Map<String, Value>>;

    /// The fields of `index` that take numbers of tokens, not words: the `sparse_vector` ones.
    fn by_number(&self, index: &str) -> Vec<String>;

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
            aborted: None,
            room: Room::default(),
            models: None,
            target: None,
            used: None,
            ended: None,
        }
    }

    /// What models say, for a processor that has to ask them.
    ///
    /// # Errors
    ///
    /// Nobody asks them for whoever runs the processor.
    pub(super) fn models(&mut self) -> Result<&mut Models, IndexError> {
        self.models.as_deref_mut().ok_or_else(|| {
            let why = "no model can be asked here";
            IndexError::of(ErrorKind::IllegalStateException, why)
        })
    }

    /// Keeps that a run of `operation`, which began at `since`, ended.
    pub fn ended(&mut self, operation: &Arc<Operation>, since: Instant, failed: bool) {
        if let Some(ended) = &mut self.ended {
            ended.push(Ended::now(operation, since, failed));
        }
    }

    /// The failure of the `if` of `processor`, which only the pipeline's `on_failure` handles.
    fn unclear(&mut self, processor: &Processor, error: IndexError) -> Box<Failure> {
        if self.trace.is_some() {
            self.aborted.get_or_insert_with(|| error.clone());
        }
        Box::new(Failure {
            error,
            kind: "conditional".to_owned(),
            tag: processor.tag.clone(),
        })
    }

    fn record(&mut self, processor: &Processor, status: Status, doc: Option<&Document>) {
        if let Some(trace) = &mut self.trace {
            let held = status != Status::Skipped;
            let condition = processor.condition.as_ref();
            trace.push(Trace {
                kind: processor.kind.clone(),
                tag: processor.tag.clone(),
                description: processor.description.clone(),
                status,
                condition: condition.map(|condition| (condition.shown().to_owned(), held)),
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

    /// Its type as `_nodes/stats` shows it: OpenSearch wraps one with an `if` into another.
    fn shown_kind(&self) -> &str {
        match self.condition {
            Some(_) => "conditional",
            None => &self.kind,
        }
    }

    /// Goes on counting where `old` stands, if that has the same type.
    pub(super) fn count_on(&mut self, old: &Self) {
        if self.shown_kind() == old.shown_kind() {
            self.counted = Arc::clone(&old.counted);
        }
    }

    /// What it did, for `_nodes/stats`.
    pub(super) fn stats(&self) -> Value {
        let stats = self.counted.shown();
        json!({ self.name.clone(): {"type": self.shown_kind(), "stats": stats} })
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
        if let Some(condition) = &processor.condition {
            match condition.holds(doc) {
                Ok(true) => {}
                Ok(false) => {
                    env.record(processor, Status::Skipped, None);
                    continue;
                }
                Err(error) => return Err(env.unclear(processor, error)),
            }
        }
        // A `pipeline` processor shows before the processors of the pipeline it runs, without a document.
        if processor.kind == "pipeline" {
            env.record(processor, Status::Success, None);
        }
        if let Some(used) = &mut env.used {
            used.extend(&processor.usage);
        }
        let since = Instant::now();
        // As in OpenSearch, a verbose `_simulate` does not count the processors of its own pipeline.
        let counts = env.trace.is_none() || env.running.len() > 1;
        let ran = processor.step.run(doc, env);
        if counts {
            env.ended(&processor.counted, since, ran.is_err());
        }
        let flow = match ran {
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
        failure.error.root().reason.clone().into(),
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

#[cfg(test)]
pub(super) mod tests;
