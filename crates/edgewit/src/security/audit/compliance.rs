//! Compliance events (ADR 0076), as the plugin records them: `COMPLIANCE_DOC_WRITE` for each document a request
//! writes or deletes in a watched index, seen by the primary shard that writes it ([`Watcher`]), and
//! `COMPLIANCE_DOC_READ` for each document a get, multi-get, search, multi-search or scroll returns with watched
//! fields ([`documents_read`]). The audit log's own index of the day is never watched.
//!
//! A read event is built from the response, so it shows only the fields the request was given: source filtering and
//! field-level security are applied, as they are before the plugin's read callback sees a document.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    response::Response,
};
use edgewit_core::{
    routing,
    shard::{
        Outcome,
        watch::{self, Write},
    },
};
use edgewit_security::audit::{
    Category, Event,
    compliance::{Operation, Written},
    json::Json,
};

use super::{SCOPE, Scope};

/// The actions whose responses hold the documents they read.
const READS: [&str; 5] = [
    "indices:data/read/get",
    "indices:data/read/mget",
    "indices:data/read/search",
    "indices:data/read/msearch",
    "indices:data/read/scroll",
];

/// Sees the writes of the request that runs now, through its scope.
#[derive(Debug)]
pub struct Watcher;

impl watch::Watcher for Watcher {
    fn watches(&self, index: &str) -> bool {
        SCOPE
            .try_with(|scope| scope.watches_writes(index))
            .unwrap_or(false)
    }

    fn written(&self, write: &Write<'_>) {
        let _ = SCOPE.try_with(|scope| scope.document_written(write));
    }
}

/// Records `COMPLIANCE_DOC_READ` for the documents of `response` to `action`, in the request that runs now, and gives
/// the response back.
pub async fn documents_read(action: &str, response: Response) -> Response {
    let Ok(scope) = SCOPE.try_with(Arc::clone) else {
        return response;
    };
    if !READS.contains(&action) || !response.status().is_success() || !scope.watches_reads() {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = match to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::error!("cannot read a response for the compliance audit log: {err}");
            return Response::from_parts(parts, Body::empty());
        }
    };
    if let Ok(json) = serde_json::from_slice::<Json>(&bytes) {
        scope.documents_read(&json);
    }
    Response::from_parts(parts, Body::from(bytes))
}

impl Scope {
    fn watches_writes(&self, index: &str) -> bool {
        self.rules.compliance().writes(index, self.user()) && !self.auditor.is_audit_index(index)
    }

    fn watches_reads(&self) -> bool {
        self.rules.compliance().reads(self.user())
    }

    fn document_written(&self, write: &Write<'_>) {
        if !self.watches_writes(write.index) {
            return;
        }
        let operation = match write.outcome {
            Outcome::Created => Operation::Create,
            Outcome::Deleted => Operation::Delete,
            _ => Operation::Update,
        };
        let mut event = self.compliance_event(Category::ComplianceDocWrite);
        self.rules.compliance().add_write(
            &mut event.0,
            &Written {
                index: write.index,
                shard: write.shard,
                id: write.id,
                before: write.before,
                after: write.after,
                operation,
                version: write.version,
            },
        );
        self.auditor.record(event);
    }

    fn documents_read(&self, response: &Json) {
        let mut documents = Vec::new();
        collect_documents(response, &mut documents);
        for document in documents {
            let text = |key| match document.get(key) {
                Some(Json::String(text)) => Some(text.as_str()),
                _ => None,
            };
            let (Some(index), Some(id), Some(source)) =
                (text("_index"), text("_id"), document.get("_source"))
            else {
                continue;
            };
            if self.auditor.is_audit_index(index) {
                continue;
            }
            let fields = self.rules.compliance().read_fields(index, source);
            if fields.is_empty() {
                continue;
            }
            let mut event = self.compliance_event(Category::ComplianceDocRead);
            self.rules
                .compliance()
                .add_read(&mut event.0, index, id, &fields);
            let shards = self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.get(index))
                .map(|meta| meta.settings.number_of_shards);
            if let Some(shards) = shards {
                let routing = text("_routing").unwrap_or(id);
                event
                    .0
                    .set("audit_trace_shard_id", routing::shard_of(routing, shards));
            }
            self.auditor.record(event);
        }
    }

    /// A compliance event: no layer, the client address and the effective user.
    fn compliance_event(&self, category: Category) -> (Event, i64) {
        let (mut event, millis) = self.auditor.event(category, None);
        if let Some(remote) = &self.remote {
            event.set("audit_request_remote_address", remote.as_str());
        }
        event.set("audit_request_effective_user", self.user());
        (event, millis)
    }
}

/// The documents of a get, multi-get, search, multi-search or scroll response: objects with `_index` and `_source`,
/// found under `hits`, `docs` and `responses`.
fn collect_documents<'a>(value: &'a Json, found: &mut Vec<&'a Json>) {
    if value.get("_index").is_some() && value.get("_source").is_some() {
        found.push(value);
        return;
    }
    for key in ["hits", "docs", "responses"] {
        match value.get(key) {
            Some(Json::Array(items)) => {
                for item in items {
                    collect_documents(item, found);
                }
            }
            Some(object @ Json::Object(_)) => collect_documents(object, found),
            _ => {}
        }
    }
}
