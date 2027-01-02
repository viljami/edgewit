//! What becomes of the operations of a `_bulk` (ADR 0515): one event for each with `resolve_bulk_requests`, which names
//! its document and shard; without it, one for each shard that the user may not write to.

use std::sync::Arc;

use edgewit_core::{
    bulk::{Action, Operation},
    catalog::Catalog,
};
use edgewit_security::audit::{Category, event, request_type};
use serde_json::{Value, json};

use super::{SCOPE, Scope};
use crate::security::bodies::items::BULK_ITEM;

/// Gathers the operations of the `_bulk` that runs now, if it is audited.
pub struct Told {
    scope: Option<Arc<Scope>>,
    items: Vec<Item>,
}

/// What an event tells of an operation.
#[derive(PartialEq)]
struct Item {
    granted: bool,
    index: String,
    shard: Option<u32>,
    /// `None` for all operations on the shard.
    alone: Option<Alone>,
}

#[derive(PartialEq)]
struct Alone {
    request: &'static str,
    id: Option<String>,
    body: Option<String>,
}

impl Told {
    #[must_use]
    pub fn begin() -> Self {
        Self {
            scope: SCOPE.try_with(Arc::clone).ok(),
            items: Vec::new(),
        }
    }

    /// Takes `operation`, which `text` holds as it was sent, and whether the user may do it.
    pub fn tell(&mut self, catalog: &Catalog, operation: &Operation, text: &[u8], granted: bool) {
        let Some(scope) = &self.scope else {
            return;
        };
        let resolves = scope.rules.resolves_bulk();
        let kind = request_type::of(BULK_ITEM);
        let is_recorded = || {
            let category = category(granted);
            scope
                .rules
                .transport(category, scope.user(), BULK_ITEM, kind)
        };
        if granted && !resolves || !is_recorded() {
            return;
        }
        let item = Item {
            granted,
            index: operation.index.clone(),
            shard: shard(catalog, operation),
            alone: resolves.then(|| Alone {
                request: request(operation.action),
                id: operation.id.clone(),
                body: scope
                    .rules
                    .logs_body()
                    .then(|| body(operation.action, text))
                    .flatten(),
            }),
        };
        if resolves || !self.items.contains(&item) {
            self.items.push(item);
        }
    }

    /// Records the events.
    pub fn record(self) {
        let Some(scope) = self.scope else {
            return;
        };
        for item in self.items {
            let category = category(item.granted);
            let Some((mut event, at)) = scope.transport_event(category, BULK_ITEM, &[&item.index])
            else {
                continue;
            };
            if let Some(alone) = item.alone {
                event.set("audit_transport_request_type", alone.request);
                if let Some(id) = alone.id {
                    event.set("audit_trace_doc_id", id);
                }
                if let Some(shard) = item.shard {
                    event.set("audit_trace_shard_id", shard);
                }
                event.set_body(alone.body);
            }
            scope.auditor.record((event, at));
        }
    }
}

fn category(granted: bool) -> Category {
    if granted {
        Category::GrantedPrivileges
    } else {
        Category::MissingPrivileges
    }
}

/// The class of OpenSearch's request for `action`.
fn request(action: Action) -> &'static str {
    match action {
        Action::Delete => "DeleteRequest",
        Action::Update => "UpdateRequest",
        Action::Index | Action::Create => "IndexRequest",
    }
}

/// The shard `operation` goes to, if its index exists and its document has an id already.
fn shard(catalog: &Catalog, operation: &Operation) -> Option<u32> {
    let meta = catalog.get(&catalog.write_index(&operation.index).ok()?)?;
    let routing = operation.routing.as_deref();
    Some(
        meta.settings
            .placement()
            .shard(operation.id.as_deref()?, routing),
    )
}

/// What an operation, sent as `text`, writes: the document, or the script or partial document of an update.
fn body(action: Action, text: &[u8]) -> Option<String> {
    let (_, sent) = text.split_at(text.iter().position(|&byte| byte == b'\n')? + 1);
    let shown = match action {
        Action::Delete => return None,
        Action::Index | Action::Create => return Some(event::body_text("", sent.trim_ascii())),
        Action::Update => {
            let mut update: Value = serde_json::from_slice(sent).ok()?;
            match update["script"].take() {
                Value::Null => update["doc"].take(),
                Value::String(source) => json!({"source": source, "lang": "painless"}),
                script => script,
            }
        }
    };
    (!shown.is_null()).then(|| shown.to_string())
}
