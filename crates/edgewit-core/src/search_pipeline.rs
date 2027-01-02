//! Search pipelines (ADR 0228): stored lists of processors that change a search before it runs and its answer before it
//! is sent.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/index/>

pub mod asked;
mod counts;
mod long;
mod phase;
pub mod request;
pub mod response;
pub mod store;
mod watch;

use std::{collections::BTreeMap, sync::Arc};

use edgewit_neural_stats::usage::{self, Usage};
use edgewit_painless::value::MapKind;
use serde_json::{Map, Value};

use asked::Written;
use counts::Half;
pub use watch::Watch;
use watch::{Counted, Name};

use crate::{
    error::IndexError,
    ingest::{config::Config, java, models::Models},
    painless::{self, Carried},
    scripts::Scripts,
    search::{hybrid::Fusion, template_query},
};

/// The id of a pipeline that a search has in its body.
pub const AD_HOC: &str = "_ad_hoc_pipeline";

/// The name of no pipeline.
pub const NONE: &str = "_none";

/// What the processors of one search leave for those that come after them.
#[derive(Debug, Default)]
pub struct State {
    /// What they keep under a name, such as how many hits the search asked for.
    kept: BTreeMap<String, Carried>,
    /// The routing values of the shards that are searched, with commas between them: those of the request, or of a
    /// processor. `None` for all shards.
    pub routing: Option<String>,
    /// The names of the indices, as the search gives them; none when it names none.
    pub indices: Vec<String>,
    /// The index that an agent chose instead.
    pub index: Option<String>,
    /// What an agent said about the query of the search.
    pub written: Option<Written>,
    /// What models said to the request processors, and what those still want to know.
    pub models: Models,
    /// What the processors that ran are counted as.
    pub used: Vec<Usage>,
    /// What each processor did.
    pub watch: Watch,
}

impl State {
    /// That of a search which came with `routing`.
    #[must_use]
    pub fn routed(routing: Option<String>, watch: Watch) -> Self {
        Self {
            routing,
            watch,
            ..Self::default()
        }
    }

    /// What the processors kept, as JSON.
    fn known(&self) -> Result<BTreeMap<String, Value>, IndexError> {
        let kept = self.kept.iter();
        kept.map(|(name, value)| {
            let value = painless::left(&value.clone().into_value())?;
            Ok((name.clone(), value))
        })
        .collect()
    }

    /// Keeps `value` under `name`.
    fn keep(&mut self, name: &str, value: &Value) -> Result<(), IndexError> {
        let value = painless::value_of(value, MapKind::Linked);
        let refuse = |class: &str| format!("Edgewit cannot keep a [{class}] of a model");
        let value = Carried::of(&value, &refuse)?;
        self.kept.insert(name.to_owned(), value);
        Ok(())
    }
}

/// What the processors of an answer know besides it.
#[derive(Debug)]
pub struct Context<'a> {
    /// What the request processors left.
    pub state: &'a State,
    /// The body of the search, as they left it.
    pub search: &'a Map<String, Value>,
    /// What models said to the processors, and what those still want to know.
    pub models: &'a mut Models,
    /// Where the processors that ran are counted.
    pub used: &'a mut Vec<Usage>,
    /// What each processor did.
    pub watch: &'a mut Watch,
}

/// The name `prefix` gives `original_size` in the [`State`].
fn original_size(prefix: Option<&str>) -> String {
    match prefix {
        Some(prefix) => format!("{prefix}.original_size"),
        None => "original_size".to_owned(),
    }
}

/// A processor and whether the search goes on when it fails.
#[derive(Debug)]
struct Processor<S: ?Sized> {
    name: Name,
    ignore_failure: bool,
    usage: Vec<Usage>,
    step: Box<S>,
}

/// A parsed pipeline.
#[derive(Debug)]
pub struct Pipeline {
    counted: Counted,
    request: Vec<Processor<dyn request::Step>>,
    /// What its phase results processors make of the scores of a `hybrid`.
    pub fusion: Option<Fusion>,
    /// What that is counted as.
    pub fusing: Vec<Usage>,
    response: Vec<Processor<dyn response::Step>>,
}

impl Pipeline {
    /// Parses `body`, the pipeline `id`: `request_processors`, `response_processors`, `description` and `version`. Its
    /// processors find the stored `scripts`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for a body it refuses, and its `illegal_argument_exception` for a processor that it,
    /// or Edgewit, does not have.
    pub fn parse(
        id: &str,
        body: &Value,
        scripts: Option<&Arc<Scripts>>,
    ) -> Result<Self, IndexError> {
        let mut map = body.as_object().cloned().unwrap_or_default();
        text("description", map.remove("description"))?;
        if let Some(version) = map.remove("version").filter(|value| !value.is_null()) {
            let version = java::to_string(&version);
            if version.parse::<i32>().is_err() {
                return Err(property(
                    "version",
                    &format!("property cannot be converted to an int [{version}]"),
                ));
            }
        }
        let mut request = processors(&mut map, Half::Request.option(), |config| {
            request::parse(config, scripts)
        })?;
        for processor in &mut request {
            processor.ignore_failure &= !processor.step.is_needed();
        }
        let phases = processors(&mut map, "phase_results_processors", phase::parse)?;
        let response = processors(&mut map, Half::Response.option(), response::parse)?;
        if !map.is_empty() {
            let names: Vec<&str> = map.keys().map(String::as_str).collect();
            return Err(IndexError::parse(format!(
                "pipeline [{id}] doesn't support one or more provided configuration parameters [{}]",
                names.join(", ")
            )));
        }
        // The first joins the scores, and leaves nothing to join to those after it.
        let first = phases.into_iter().next();
        let (mut fusion, fusing) = first.map(|phase| (*phase.step, phase.usage)).unzip();
        if let Some(fusion) = &mut fusion {
            fusion.explains = response
                .iter()
                .any(|processor| processor.name.kind == response::EXPLANATION);
        }
        Ok(Self {
            counted: Counted {
                id: id.to_owned(),
                ..Counted::default()
            },
            request,
            fusion,
            fusing: fusing.unwrap_or_default(),
            response,
        })
    }

    /// Changes `body`, that of a search, by the request processors from the one at `from` on. `Some` says which one waits
    /// for the models of `state`, as in [`Pipeline::after`].
    ///
    /// # Errors
    ///
    /// The failure of a processor without `ignore_failure`.
    pub fn before(
        &self,
        body: &mut Map<String, Value>,
        state: &mut State,
        from: usize,
    ) -> Result<Option<usize>, IndexError> {
        let ran = self.run_before(body, state, from);
        if !matches!(ran, Ok(Some(_))) {
            state.watch.close(ran.is_err());
        }
        if let Some(at) = ran? {
            return Ok(Some(at));
        }
        if template_query::is_in(body) {
            template_query::fill(body, &state.known()?)?;
        }
        Ok(None)
    }

    fn run_before(
        &self,
        body: &mut Map<String, Value>,
        state: &mut State,
        from: usize,
    ) -> Result<Option<usize>, IndexError> {
        if !self.request.is_empty() {
            state.watch.open(&self.counted, Half::Request);
        }
        for (at, processor) in self.request.iter().enumerate().skip(from) {
            let name = &processor.name;
            let input = || Value::Object(body.clone());
            state
                .watch
                .start(&self.counted, (Half::Request, name), input);
            let ran = processor.step.run(body, state);
            if ran.is_ok() && state.models.take_wait() {
                return Ok(Some(at));
            }
            state.used.extend(&processor.usage);
            let ran = (ran, processor.ignore_failure);
            let output = || Value::Object(body.clone());
            state.watch.end(name, ran, output)?;
        }
        Ok(None)
    }

    /// Whether a model has a say in what the search is. Its queries are known only when [`Pipeline::before`] is through.
    #[must_use]
    pub fn asks_first(&self) -> bool {
        self.request
            .iter()
            .any(|processor| processor.step.asks_model())
    }

    /// The model for a `neural` query of `field` that names none; `None` when no processor gives models.
    ///
    /// # Errors
    ///
    /// None of the processors that give models has one for `field`.
    pub fn model_for(&self, field: &str) -> Result<Option<String>, IndexError> {
        let mut givers = self
            .request
            .iter()
            .filter(|processor| !processor.ignore_failure);
        let mut models = self
            .request
            .iter()
            .filter_map(|processor| processor.step.models());
        match models.find_map(|models| models.of(field)) {
            None if givers.any(|giver| giver.step.models().is_some()) => {
                Err(IndexError::illegal_argument(
                    "model id must be provided in neural query or a default model id must be set in search request processor",
                ))
            }
            found => Ok(found),
        }
    }

    /// Changes `answer`, that of a search, by the response processors from the one at `from` on. `Some` says which one
    /// waits for models: it left the answer alone, and wants to run again once they were asked.
    ///
    /// # Errors
    ///
    /// The failure of a processor without `ignore_failure`.
    pub fn after(
        &self,
        answer: &mut Value,
        context: &mut Context<'_>,
        from: usize,
    ) -> Result<Option<usize>, IndexError> {
        let ran = self.run_after(answer, context, from);
        if !matches!(ran, Ok(Some(_))) {
            context.watch.close(ran.is_err());
        }
        ran
    }

    fn run_after(
        &self,
        answer: &mut Value,
        context: &mut Context<'_>,
        from: usize,
    ) -> Result<Option<usize>, IndexError> {
        if !self.response.is_empty() {
            context.watch.open(&self.counted, Half::Response);
        }
        for (at, processor) in self.response.iter().enumerate().skip(from) {
            let name = &processor.name;
            let input = || answer["hits"]["hits"].clone();
            let half = (Half::Response, name);
            context.watch.start(&self.counted, half, input);
            let ran = processor.step.run(answer, context);
            if ran.is_ok() && context.models.take_wait() {
                return Ok(Some(at));
            }
            context.used.extend(&processor.usage);
            let ran = (ran, processor.ignore_failure);
            let output = || answer["hits"]["hits"].clone();
            context.watch.end(name, ran, output)?;
        }
        Ok(None)
    }
}

/// The processors `map` has under `name`, whose own options `parse` reads.
fn processors<S: ?Sized>(
    map: &mut Map<String, Value>,
    name: &str,
    parse: impl Fn(&mut Config) -> Result<Box<S>, IndexError>,
) -> Result<Vec<Processor<S>>, IndexError> {
    let list = map.remove(name);
    let mut processors = Vec::new();
    for (kind, options) in named(name, list.as_ref())? {
        let Value::Object(options) = options else {
            return Err(property(
                name,
                &format!(
                    "[{kind}] isn't a map, but of type [{}]",
                    java::type_name(options)
                ),
            ));
        };
        let usage = usage::search(kind, options);
        let mut options = options.clone();
        let tag = text("tag", options.remove("tag"))?;
        text("description", options.remove("description"))?;
        let ignore_failure = match options.remove("ignore_failure") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(ignored)) => ignored,
            Some(other) => return Err(wrong("ignore_failure", "a boolean", &other)),
        };
        let shown = tag.as_ref().map(|tag| format!(":{tag}"));
        let name = Name {
            kind: kind.to_owned(),
            tag: tag.clone(),
        };
        let mut config = Config::new(kind, tag, options);
        let step = parse(&mut config)?;
        let left = config.left();
        if !left.is_empty() {
            return Err(IndexError::parse(format!(
                "processor [{kind}{}] doesn't support one or more provided configuration parameters: [{}]",
                shown.unwrap_or_default(),
                left.join(", ")
            )));
        }
        processors.push(Processor {
            name,
            ignore_failure,
            usage,
            step,
        });
    }
    Ok(processors)
}

/// Each processor of `list`, the option `name`: its type and its options.
fn named<'a>(name: &str, list: Option<&'a Value>) -> Result<Vec<(&'a str, &'a Value)>, IndexError> {
    let items = match list {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(other) => return Err(wrong(name, "a list", other)),
    };
    let mut found = Vec::new();
    for item in items {
        let Value::Object(map) = item else {
            return Err(wrong(name, "a list of maps", item));
        };
        found.extend(map.iter().map(|(kind, options)| (kind.as_str(), options)));
    }
    Ok(found)
}

/// The option `name`, which is text when it is there.
fn text(name: &str, value: Option<Value>) -> Result<Option<String>, IndexError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(wrong(name, "a string", &other)),
    }
}

fn wrong(name: &str, what: &str, value: &Value) -> IndexError {
    let found = java::type_name(value);
    property(
        name,
        &format!("property isn't {what}, but of type [{found}]"),
    )
}

/// OpenSearch's error for the option `name`.
fn property(name: &str, mistake: &str) -> IndexError {
    IndexError::parse(format!("[{name}] {mistake}")).with_metadata("property_name", name)
}

/// OpenSearch's error for a processor of a type that is not there.
fn unknown(kind: &str) -> IndexError {
    IndexError::illegal_argument(format!("Invalid processor type {kind}"))
}

#[cfg(test)]
mod tests;
