//! The pipelines of the operations of one request, which ask models together (ADR 0341).

use std::time::Instant;

use edgewit_core::{
    bulk::{Action, Operation, Payload},
    engine::Engine,
    ingest::models::Models,
};

use serde_json::Value;

use super::{
    Ingest,
    apply::{ROOM, ROUNDS, Write, too_many_rounds},
    batch::{Batch, Done},
    named::Named,
};

impl Ingest {
    /// Runs [`Ingest::prepare`] on each `index` and `create` of `operations`. Returns the operations to write, and
    /// the items of those that failed or were dropped, by position; the time the pipelines took when any ran.
    #[must_use]
    pub fn operations(
        &self,
        engine: &Engine,
        operations: Vec<Operation>,
        requested: Option<&str>,
    ) -> Batch {
        self.operations_in(engine, operations, requested, &mut ROOM.clone())
    }

    /// As [`Ingest::operations`], for a part of a request whose documents may still be split into `room` bytes.
    pub(crate) fn operations_in(
        &self,
        engine: &Engine,
        operations: Vec<Operation>,
        requested: Option<&str>,
        room: &mut usize,
    ) -> Batch {
        let mut batch = Batch::default();
        let mut run = Together {
            ingest: self,
            named: Named::on(engine),
            requested,
            room,
            models: Models::default(),
            waiting: Vec::new(),
            has_run: false,
        };
        let started = Instant::now();
        for (position, mut operation) in operations.into_iter().enumerate() {
            let Some(source) = source(&mut operation) else {
                batch.write.push(((position, 0), operation));
                continue;
            };
            let waiting = Waiting {
                position,
                operation,
                source,
                at: None,
            };
            run.attempt(waiting, &mut batch);
            if run.models.pending() >= TEXTS {
                run.settle(&mut batch);
            }
        }
        run.settle(&mut batch);
        batch.took = run.has_run.then(|| started.elapsed());
        batch.sort();
        batch
    }
}

/// The document that `operation` gives its pipelines, taken out of it; `None` when it gives none.
fn source(operation: &mut Operation) -> Option<String> {
    match &mut operation.payload {
        Payload::Source(source) if matches!(operation.action, Action::Index | Action::Create) => {
            Some(std::mem::take(source))
        }
        Payload::Update(request) => {
            let document = std::mem::take(request.inserted()?);
            Some(Value::Object(document).to_string())
        }
        _ => None,
    }
}

/// How many texts wait before models are asked: their answers are in memory all at once.
const TEXTS: usize = 256;

/// An operation whose pipelines are to run.
struct Waiting {
    position: usize,
    operation: Operation,
    source: String,
    /// When it came.
    at: Option<String>,
}

/// The pipelines of the operations of one request.
struct Together<'a> {
    ingest: &'a Ingest,
    named: Named<'a>,
    requested: Option<&'a str>,
    room: &'a mut usize,
    models: Models,
    /// The operations that wait for models.
    waiting: Vec<Waiting>,
    has_run: bool,
}

impl Together<'_> {
    /// Adds to `batch` what the pipelines of `waiting` make of it, unless it has to wait for a model.
    fn attempt(&mut self, mut waiting: Waiting, batch: &mut Batch) {
        let operation = &waiting.operation;
        let named = operation.pipeline.as_deref().or(self.requested);
        // As in OpenSearch, an update hides its id from them, and names a pipeline only for its `upsert`.
        let (id, pipeline) = match &operation.payload {
            Payload::Update(request) => (None, named.filter(|_| request.upsert.is_some())),
            _ => (operation.id.as_deref(), named),
        };
        let write = Write {
            index: &operation.index,
            id,
            routing: operation.routing.as_deref(),
            source: &waiting.source,
            pipeline,
        };
        let kept = (&mut self.models, &mut waiting.at);
        let ran = self.ingest.attempt(&self.named, write, self.room, kept);
        let place = (waiting.position, 0);
        match ran {
            None => self.waiting.push(waiting),
            Some(Ok((prepared, any))) => {
                self.has_run |= any;
                batch.add(waiting.position, waiting.operation, prepared);
            }
            Some(Err(error)) => {
                self.has_run = true;
                let failed = Done::in_pipeline(waiting.operation, error);
                batch.done.push((place, failed));
            }
        }
    }

    /// Asks the models, and runs the pipelines of the operations that wait for them, until none does.
    fn settle(&mut self, batch: &mut Batch) {
        for _ in 0..ROUNDS {
            if self.waiting.is_empty() {
                break;
            }
            let caller = self.ingest.caller.as_deref();
            self.ingest.models.ask(&mut self.models, caller);
            for waiting in std::mem::take(&mut self.waiting) {
                self.attempt(waiting, batch);
            }
        }
        for waiting in std::mem::take(&mut self.waiting) {
            let failed = Done::in_pipeline(waiting.operation, too_many_rounds());
            batch.done.push(((waiting.position, 0), failed));
        }
        self.models = Models::default();
    }
}
