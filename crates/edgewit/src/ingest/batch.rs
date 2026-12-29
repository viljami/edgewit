//! A batch of `_bulk` operations after its pipelines (ADR 0042), and the items it answers. An operation whose document
//! was split writes several, and answers one item for them all (ADR 0184).

use std::collections::{BTreeSet, HashMap};

use edgewit_core::{
    bulk::{Action, Item, Operation, Payload},
    engine::Engine,
    error::IndexError,
    if_match::IfMatch,
};
use serde_json::{Value, json};

use super::apply::{Ingested, Prepared};
use crate::{auto_create::AutoCreate, documents::Refresh};

/// Where an operation stands: its position in the batch, and that of the part it writes when its document was split.
pub type Place = (usize, usize);

/// A bulk batch after its pipelines.
#[derive(Debug, Default)]
pub struct Batch {
    /// The operations to write.
    pub write: Vec<(Place, Operation)>,
    /// The operations that end here.
    pub done: Vec<(Place, Done)>,
    /// The positions of the documents that were split.
    pub split: BTreeSet<usize>,
    /// How long the pipelines took, when any ran.
    pub took: Option<std::time::Duration>,
}

impl Batch {
    /// Adds what the pipelines made of the `operation` at `position`.
    pub(crate) fn add(&mut self, position: usize, mut operation: Operation, prepared: Prepared) {
        let place = (position, 0);
        match prepared {
            Prepared::Write(document) if operation.action == Action::Update => {
                match update(&mut operation, &document.source) {
                    Ok(()) => self.write.push((place, operation)),
                    Err(error) => {
                        self.done.push((place, Done::in_pipeline(operation, error)));
                    }
                }
            }
            Prepared::Split(_) if operation.action == Action::Update => {
                let why = "an ingest pipeline cannot split a document that is updated";
                let failed = Done::in_pipeline(operation, IndexError::illegal_argument(why));
                self.done.push((place, failed));
            }
            Prepared::Write(document) => self.write.push((place, with(operation, document))),
            Prepared::Split(documents) => {
                if let Err(error) = unconditional(operation.if_match) {
                    self.done.push((place, Done::failed(operation, error)));
                    return;
                }
                self.split.insert(position);
                let parts = documents.into_iter().enumerate();
                let parts = parts
                    .map(|(part, document)| ((position, part), with(operation.clone(), document)));
                self.write.extend(parts);
            }
            Prepared::Dropped { index, id } => self.done.push((
                place,
                Done::Dropped {
                    action: ended(operation.action),
                    index,
                    id: id.unwrap_or_else(|| "auto-generated".to_owned()),
                },
            )),
        }
    }

    /// Puts what became of the operations back in their order.
    pub(super) fn sort(&mut self) {
        self.write.sort_by_key(|(place, _)| *place);
        self.done.sort_by_key(|(place, _)| *place);
    }

    /// A batch for each of its `count` operations.
    pub(crate) fn each(self, count: usize) -> Vec<Self> {
        let mut each: Vec<Self> = std::iter::repeat_with(Self::default).take(count).collect();
        for (place, operation) in self.write {
            each[place.0].write.push((place, operation));
        }
        for (place, done) in self.done {
            each[place.0].done.push((place, done));
        }
        for position in self.split {
            each[position].split.insert(position);
        }
        each
    }

    /// The batch without the operations that would fail: those with a bad id, or on an index that may not be created.
    pub(crate) fn checked(mut self, engine: &Engine, auto_create: &AutoCreate) -> Self {
        self.check_ids();
        self.create_missing(engine, auto_create);
        self
    }

    /// Fails the operations whose id, which a pipeline may have given, OpenSearch refuses: as a line of a `_bulk` body
    /// it would refuse the others too.
    pub(crate) fn check_ids(&mut self) {
        for (place, operation) in std::mem::take(&mut self.write) {
            let checked = operation
                .id
                .as_deref()
                .map_or(Ok(()), edgewit_core::id::check);
            match checked {
                Ok(()) => self.write.push((place, operation)),
                Err(error) => self.done.push((place, Done::failed(operation, error))),
            }
        }
    }

    /// Fails the operations that must go through an alias, and do not (ADR 0303).
    fn check_aliases(&mut self, engine: &Engine) {
        // As in OpenSearch, a delete goes through any name.
        let is_asked = |operation: &Operation| {
            operation.if_match.alias_only && operation.action != Action::Delete
        };
        if !self.write.iter().any(|(_, operation)| is_asked(operation)) {
            return;
        }
        let catalog = engine.catalog();
        for (place, operation) in std::mem::take(&mut self.write) {
            let checked = operation.if_match.check_alias(catalog, &operation.index);
            match checked.err().filter(|_| is_asked(&operation)) {
                None => self.write.push((place, operation)),
                Some(error) => self.done.push((place, Done::failed(operation, error))),
            }
        }
    }

    /// Creates the missing indices the operations ask for (ADR 0124). The operations on one that is refused fail,
    /// deletes included, as in OpenSearch; deletes alone ask for no index.
    pub(crate) fn create_missing(&mut self, engine: &Engine, auto_create: &AutoCreate) {
        self.check_aliases(engine);
        let asked: BTreeSet<&str> = self
            .write
            .iter()
            .filter(|(_, operation)| operation.action != Action::Delete)
            .map(|(_, operation)| operation.index.as_str())
            .collect();
        let refused: HashMap<String, IndexError> = asked
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), auto_create.ensure(engine, name).err()?)))
            .collect();
        if refused.is_empty() {
            return;
        }
        for (place, operation) in std::mem::take(&mut self.write) {
            match refused.get(&operation.index) {
                None => self.write.push((place, operation)),
                Some(error) => self
                    .done
                    .push((place, Done::failed(operation, error.clone()))),
            }
        }
    }
}

/// Refuses a `condition` on a document that was split: it is about a document that is not written.
pub(crate) fn unconditional(condition: IfMatch) -> Result<(), IndexError> {
    if condition.is_conditional() || condition.version.is_given() {
        return Err(IndexError::illegal_argument(
            "a document written with [if_seq_no] and [if_primary_term], or with a [version], cannot be split",
        ));
    }
    Ok(())
}

/// The action that the item of an operation names which its pipelines end. OpenSearch runs them on what an `update` would
/// `index`, and answers that.
fn ended(action: Action) -> Action {
    if action == Action::Update {
        Action::Index
    } else {
        action
    }
}

/// Gives the update `operation` the `source` that its pipelines left of the document that it gave them.
fn update(operation: &mut Operation, source: &str) -> Result<(), IndexError> {
    let document = edgewit_core::document::parse(source.as_bytes())?;
    if let Payload::Update(request) = &mut operation.payload
        && let Some(inserted) = request.inserted()
    {
        *inserted = document;
    }
    Ok(())
}

/// `operation` with `document` to write.
fn with(operation: Operation, document: Ingested) -> Operation {
    Operation {
        index: document.index,
        id: document.id,
        routing: document.routing,
        payload: Payload::Source(document.source),
        ..operation
    }
}

/// The `items` of a request, in its order, from those of what it wrote, by place. The items at a position of `split`
/// become one.
pub(crate) fn in_order(mut items: Vec<(Place, Value)>, split: &BTreeSet<usize>) -> Vec<Value> {
    items.sort_by_key(|(place, _)| *place);
    let mut ordered: Vec<Value> = Vec::with_capacity(items.len());
    let mut items = items.into_iter().peekable();
    while let Some(((position, _), item)) = items.next() {
        if !split.contains(&position) {
            ordered.push(item);
            continue;
        }
        let mut parts = vec![item];
        while let Some((_, part)) = items.next_if(|((next, _), _)| *next == position) {
            parts.push(part);
        }
        ordered.push(joined(parts));
    }
    ordered
}

/// The item for a document that was split into those of `parts`: that of the first one that failed, else of the first,
/// with what became of each in `split_into`. A client that knows nothing of a split still sees each failure.
pub(crate) fn joined(parts: Vec<Value>) -> Value {
    let shown = parts.iter().find(|part| has_failed(part));
    let mut shown = shown.or(parts.first()).cloned().unwrap_or_default();
    let parts = parts.into_iter().filter_map(result).collect();
    if let Some(answer) = shown
        .as_object_mut()
        .and_then(|item| item.values_mut().next())
    {
        answer["split_into"] = Value::Array(parts);
    }
    shown
}

/// Whether `item` says that its operation failed.
pub(crate) fn has_failed(item: &Value) -> bool {
    let mut results = item.as_object().into_iter().flat_map(|item| item.values());
    results.any(|result| result.get("error").is_some())
}

/// What `item` says, without its action.
pub(crate) fn result(item: Value) -> Option<Value> {
    let Value::Object(item) = item else {
        return None;
    };
    item.into_iter().next().map(|(_, result)| result)
}

/// An operation that ends in its pipelines, or whose index may not be created.
#[derive(Debug)]
pub enum Done {
    Failed(Item),
    Dropped {
        action: Action,
        index: String,
        id: String,
    },
}

impl Done {
    pub(super) fn failed(operation: Operation, error: IndexError) -> Self {
        Self::Failed(Item {
            action: operation.action,
            index: operation.index,
            id: operation.id.unwrap_or_default(),
            copies: 0,
            result: Err(error),
            seen: None,
        })
    }

    /// An operation whose pipelines failed with `error`.
    pub(super) fn in_pipeline(mut operation: Operation, error: IndexError) -> Self {
        operation.id = operation.id.filter(|_| operation.action != Action::Update);
        operation.action = ended(operation.action);
        Self::failed(operation, error)
    }

    /// Its entry in the `items` of a `_bulk` answer.
    pub(crate) fn render(self) -> Value {
        match self {
            // An error says nothing about a refresh.
            Self::Failed(item) => crate::bulk::render_item(item, Refresh::No),
            Self::Dropped { action, index, id } => {
                let mut fields = crate::documents::dropped(&index, &id);
                fields["status"] = 200.into();
                json!({action.as_str(): fields})
            }
        }
    }
}

#[cfg(test)]
mod tests;
