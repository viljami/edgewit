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
use edgewit_core::shard::{
    Outcome,
    watch::{self, Write},
};
use edgewit_security::audit::{
    Category, Event, Origin,
    compliance::{Operation, Written},
    internal::{self, SECURITY_INDEX},
    json::Json,
    settings,
};
use serde_json::{Map, Value};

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

/// In the extensions of a response whose documents were recorded when they were read ([`documents_found`]).
#[derive(Debug, Clone, Copy)]
pub struct Recorded;

/// Records `COMPLIANCE_DOC_READ` for the documents of `answer`, which a search in the background found, in the request
/// that started it.
pub fn documents_found(answer: &Value) {
    let Ok(scope) = SCOPE.try_with(Arc::clone) else {
        return;
    };
    if scope.watches_reads()
        && let Ok(json) = serde_json::from_str::<Json>(&answer.to_string())
    {
        scope.documents_read(&json);
    }
}

/// Records `COMPLIANCE_DOC_READ` for the documents of `response` to `action`, in the request that runs now, and gives
/// the response back.
pub async fn documents_read(action: &str, response: Response) -> Response {
    let Ok(scope) = SCOPE.try_with(Arc::clone) else {
        return response;
    };
    let is_recorded = response.extensions().get::<Recorded>().is_some();
    if !READS.contains(&action)
        || is_recorded
        || !response.status().is_success()
        || !scope.watches_reads()
    {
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

/// Records `COMPLIANCE_INTERNAL_CONFIG_WRITE` for each configuration type that differs between `before` and `after`
/// (objects of configuration types), in the request that runs now.
pub fn internal_config_written(before: &Value, after: &Value) {
    let _ = SCOPE.try_with(|scope| scope.internal_config_written(before, after));
}

/// Records `API_TOKEN_WRITE` with `diff` (`{"action":"created","token_name":…}` or `{"action":"revoked",…}`), in
/// the request that runs now, as the plugin records it: always, when audit logging is on.
pub fn api_token_written(diff: &str) {
    let _ = SCOPE.try_with(|scope| {
        let mut event = scope.compliance_event(Category::ApiTokenWrite);
        event.0.set("audit_compliance_diff_content", diff);
        event.0.set("audit_compliance_diff_is_noop", false);
        scope.auditor.record(event);
    });
}

/// What a settings change names: the action, its request type, and the indices named and resolved.
pub struct SettingsChange<'a> {
    pub category: Category,
    pub action: &'a str,
    pub request_type: &'a str,
    pub indices: (Vec<String>, Vec<String>),
}

/// Records `CLUSTER_SETTINGS_CHANGED` or `INDEX_SETTINGS_CHANGED` for `change`, in the request that runs now, with the
/// changes `changes` lists ([`edgewit_security::audit::settings::changes`]); `changes` runs only when the event is
/// recorded.
pub fn settings_changed(change: &SettingsChange<'_>, changes: impl FnOnce() -> Vec<Value>) {
    let _ = SCOPE.try_with(|scope| scope.settings_changed(change, changes));
}

/// Records `CLUSTER_SETTINGS_CHANGED` for a `PUT /_cluster/settings` that sets `persistent` and `transient` (flat,
/// `null` to remove), while the settings are `now_persistent` and `now_transient`.
pub fn cluster_settings_changed(
    (persistent, transient): (&Map<String, Value>, &Map<String, Value>),
    (now_persistent, now_transient): (&Map<String, Value>, &Map<String, Value>),
) {
    let change = SettingsChange {
        category: Category::ClusterSettingsChanged,
        action: "cluster:admin/settings/update",
        request_type: "ClusterUpdateSettingsRequest",
        indices: (Vec::new(), Vec::new()),
    };
    settings_changed(&change, || {
        let mut all = settings::changes("persistent", &listed(persistent), |name| {
            now_persistent.get(name).and_then(text)
        });
        all.extend(settings::changes("transient", &listed(transient), |name| {
            now_transient.get(name).and_then(text)
        }));
        all
    });
}

/// Records `INDEX_SETTINGS_CHANGED` for a `PUT /{index}/_settings` on `index` that sets `update` (`index.` keys,
/// `None` to reset), with the current settings of the first index it resolves to in `catalog`.
pub fn index_settings_changed(
    index: &str,
    catalog: &edgewit_core::catalog::Catalog,
    update: &[(String, Option<String>)],
) {
    const ACTION: &str = "indices:admin/settings/update";
    const REQUEST_TYPE: &str = "UpdateSettingsRequest";
    let wanted = SCOPE
        .try_with(|scope| {
            scope.rules.transport(
                Category::IndexSettingsChanged,
                scope.user(),
                ACTION,
                Some(REQUEST_TYPE),
            )
        })
        .unwrap_or(false);
    if !wanted {
        return;
    }
    let resolved = catalog.resolve(index).unwrap_or_default();
    let mut now = Map::new();
    if let Some(meta) = resolved.first().and_then(|name| catalog.get(name)) {
        crate::cluster_settings::flatten(
            "",
            &edgewit_core::render::index(&meta)["settings"],
            &mut now,
        );
    }
    let change = SettingsChange {
        category: Category::IndexSettingsChanged,
        action: ACTION,
        request_type: REQUEST_TYPE,
        indices: (index.split(',').map(str::to_owned).collect(), resolved),
    };
    settings_changed(&change, || {
        settings::changes("index", update, |name| now.get(name).and_then(text))
    });
}

/// A flat settings map as `(name, value)`, `None` for a removal.
fn listed(map: &Map<String, Value>) -> Vec<(String, Option<String>)> {
    map.iter()
        .map(|(name, value)| (name.clone(), text(value)))
        .collect()
}

/// A setting's value as text; `None` for `null`.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

impl Scope {
    fn internal_config_written(&self, before: &Value, after: &Value) {
        if !self.rules.compliance().writes_internal(self.user()) {
            return;
        }
        for (id, old, new) in internal::changed(before, after) {
            let mut event = self.compliance_event(Category::ComplianceInternalConfigWrite);
            self.rules.compliance().add_write(
                &mut event.0,
                &Written {
                    index: SECURITY_INDEX,
                    shard: 0,
                    id: &id,
                    before: Some(&old),
                    after: Some(&new),
                    operation: Operation::Update,
                    version: None,
                },
            );
            self.auditor.record(event);
        }
    }

    fn settings_changed(&self, change: &SettingsChange<'_>, changes: impl FnOnce() -> Vec<Value>) {
        if !self.rules.transport(
            change.category,
            self.user(),
            change.action,
            Some(change.request_type),
        ) {
            return;
        }
        let changes = changes();
        if changes.is_empty() {
            return;
        }
        let (mut event, millis) =
            self.auditor
                .event(change.category, Some(Origin::Rest), Some(Origin::Transport));
        if let Some(remote) = &self.remote {
            event.set("audit_request_remote_address", remote.as_str());
        }
        self.add_user(&mut event);
        event.set("audit_transport_action", change.action);
        event.set("audit_transport_request_type", change.request_type);
        let (named, resolved) = &change.indices;
        event.add_indices(named, resolved, &self.rules);
        event.set("audit_settings_changes", changes);
        self.auditor.record((event, millis));
    }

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
                version: Some(write.version),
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
            let placement = self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.get(index))
                .map(|meta| meta.settings.placement());
            if let Some(placement) = placement {
                let shard = placement.shard(id, text("_routing"));
                event.0.set("audit_trace_shard_id", shard);
            }
            self.auditor.record(event);
        }
    }

    /// A compliance event: no layer, the client address and the effective user.
    fn compliance_event(&self, category: Category) -> (Event, i64) {
        let (mut event, millis) = self.auditor.event(category, Some(Origin::Rest), None);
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
