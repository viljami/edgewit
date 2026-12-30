//! What the search pipelines of a node did, for `_nodes/stats`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use super::AD_HOC;

/// The part of a pipeline before a search, or the one after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Half {
    Request,
    Response,
}

impl Half {
    /// The option of a pipeline that has its processors.
    pub(super) const fn option(self) -> &'static str {
        match self {
            Self::Request => "request_processors",
            Self::Response => "response_processors",
        }
    }
}

/// How often something ran, and for how long.
#[derive(Debug, Default)]
struct Operation {
    ended: u64,
    took: Duration,
    running: u64,
    failed: u64,
}

impl Operation {
    fn shown(&self) -> Value {
        json!({
            "count": self.ended,
            "time_in_millis": u64::try_from(self.took.as_millis()).unwrap_or(u64::MAX),
            "current": self.running,
            "failed": self.failed,
        })
    }
}

/// A half of a pipeline, or a processor in it by its name.
type Part = (Half, Option<String>);

/// The counts of all pipelines, and those of each that is stored.
#[derive(Debug, Default)]
struct All {
    totals: BTreeMap<Half, Operation>,
    pipelines: BTreeMap<String, BTreeMap<Part, Operation>>,
}

impl All {
    /// Changes what is counted for `part` of the pipeline `id`.
    fn change(&mut self, id: &str, part: &Part, change: impl Fn(&mut Operation)) {
        if part.1.is_none() {
            change(self.totals.entry(part.0).or_default());
        }
        // One that a search brings is in the totals only.
        if id != AD_HOC {
            let parts = self.pipelines.entry(id.to_owned()).or_default();
            change(parts.entry(part.clone()).or_default());
        }
    }
}

/// The counts of a node.
#[derive(Debug, Default)]
pub struct Counts(Mutex<All>);

impl Counts {
    fn all(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `search_pipeline` of `_nodes/stats`, with the pipelines `stored`. What is counted for others is forgotten.
    pub(super) fn shown(&self, stored: &Map<String, Value>) -> Value {
        let mut all = self.all();
        all.pipelines.retain(|id, _| stored.contains_key(id));
        let mut pipelines = Map::new();
        for (id, body) in stored {
            let counted = all.pipelines.entry(id.clone()).or_default();
            pipelines.insert(id.clone(), of_pipeline(counted, body));
        }
        let mut total = |half| all.totals.entry(half).or_default().shown();
        json!({
            "total_request": total(Half::Request),
            "total_response": total(Half::Response),
            "pipelines": pipelines,
            // Edgewit makes no processors by itself.
            "system_generated_processors": {"request_processors": [], "response_processors": []},
            "system_generated_factories": {
                "request_processor_factories": [], "response_processor_factories": [],
            },
        })
    }
}

/// The counts of the pipeline `body`, which are in `counted` with those of processors that it had before.
fn of_pipeline(counted: &mut BTreeMap<Part, Operation>, body: &Value) -> Value {
    let mut known = BTreeSet::new();
    let mut shown = Map::new();
    for (half, name) in [(Half::Request, "request"), (Half::Response, "response")] {
        let whole = counted.entry((half, None)).or_default();
        shown.insert(name.to_owned(), whole.shown());
        let lists = body[half.option()].as_array().into_iter().flatten();
        let mut processors = Vec::new();
        for (kind, options) in lists.filter_map(Value::as_object).flatten() {
            let name = named(kind, options["tag"].as_str());
            let part = (half, Some(name.clone()));
            let stats = counted.entry(part.clone()).or_default().shown();
            known.insert(part);
            processors.push(json!({name: {"type": kind, "stats": stats}}));
        }
        shown.insert(half.option().to_owned(), processors.into());
    }
    counted.retain(|part, _| part.1.is_none() || known.contains(part));
    Value::Object(shown)
}

/// The name that a processor is counted under.
pub(super) fn named(kind: &str, tag: Option<&str>) -> String {
    match tag {
        Some(tag) => format!("{kind}:{tag}"),
        None => kind.to_owned(),
    }
}

/// Something that runs. It is counted once it ended, and not if its search was cancelled.
#[derive(Debug)]
pub(super) struct Running {
    counts: Arc<Counts>,
    id: String,
    part: Part,
    since: Instant,
}

impl Running {
    pub(super) fn start(counts: &Arc<Counts>, id: &str, part: Part) -> Self {
        let id = id.to_owned();
        counts
            .all()
            .change(&id, &part, |operation| operation.running += 1);
        Self {
            counts: Arc::clone(counts),
            id,
            part,
            since: Instant::now(),
        }
    }

    /// Counts it, and says how long it ran.
    pub(super) fn end(self, failed: bool) -> Duration {
        let took = self.since.elapsed();
        self.counts.all().change(&self.id, &self.part, |operation| {
            operation.ended += 1;
            operation.took += took;
            operation.failed += u64::from(failed);
        });
        took
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.counts.all().change(&self.id, &self.part, |operation| {
            operation.running = operation.running.saturating_sub(1);
        });
    }
}

#[cfg(test)]
mod tests;
