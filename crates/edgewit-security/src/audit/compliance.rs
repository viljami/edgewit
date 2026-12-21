//! Compliance logging of documents, as the plugin's `ComplianceConfig` and `AbstractAuditLog` have it:
//! `COMPLIANCE_DOC_WRITE` for a document written or deleted in one of `write_watched_indices`, and `COMPLIANCE_DOC_READ`
//! for a document read with fields that `read_watched_fields` watches in its index. `write_ignore_users` and
//! `read_ignore_users` are never recorded. A write event shows the new source, the change as a JSON Patch
//! (`write_log_diffs`) or neither (`write_metadata_only`); a read event shows the watched fields' values, or only their
//! names (`read_metadata_only`).

use super::{Compliance, Event, diff::diff, internal, json::Json};
use crate::pattern::Patterns;

/// The compliance settings with their patterns compiled.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    enabled: bool,
    /// `internal_config`: changes to the security configuration are recorded.
    internal_config: bool,
    read_metadata_only: bool,
    write_detail: WriteDetail,
    write_indices: Patterns,
    /// Index patterns, each with the field patterns watched in the indices it matches.
    read_fields: Vec<(Patterns, Patterns)>,
    read_ignored: Patterns,
    write_ignored: Patterns,
}

/// What a write event shows of the document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum WriteDetail {
    /// The new source, or the old one of a delete.
    #[default]
    Source,
    /// The change as a JSON Patch (`write_log_diffs`).
    Diff,
    /// Neither (`write_metadata_only`).
    Metadata,
}

/// What happened to a document in a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Create,
    Update,
    Delete,
}

impl Operation {
    /// The plugin's name for it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Create => "CREATE",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        }
    }
}

/// A document written in a shard: its source before and after, and its version after.
#[derive(Debug, Clone, Copy)]
pub struct Written<'a> {
    pub index: &'a str,
    pub shard: u32,
    pub id: &'a str,
    pub before: Option<&'a str>,
    pub after: Option<&'a str>,
    pub operation: Operation,
    /// The document's version after the write; the security configuration's documents have none in Edgewit.
    pub version: Option<u64>,
}

impl Watch {
    #[must_use]
    pub fn new(compliance: &Compliance) -> Self {
        let compile = |list: &[String]| Patterns::new(list.iter().map(String::as_str));
        Self {
            enabled: compliance.enabled,
            internal_config: compliance.internal_config,
            read_metadata_only: compliance.read.read_metadata_only,
            write_detail: match (
                compliance.write.write_metadata_only,
                compliance.write.write_log_diffs,
            ) {
                (true, _) => WriteDetail::Metadata,
                (false, true) => WriteDetail::Diff,
                (false, false) => WriteDetail::Source,
            },
            write_indices: compile(&compliance.write.write_watched_indices),
            read_fields: compliance
                .read
                .read_watched_fields
                .iter()
                .map(|(index, fields)| (Patterns::new([index.as_str()]), compile(fields)))
                .collect(),
            read_ignored: compile(&compliance.read.read_ignore_users),
            write_ignored: compile(&compliance.write.write_ignore_users),
        }
    }

    /// Whether a write by `user` to `index` is recorded.
    #[must_use]
    pub fn writes(&self, index: &str, user: &str) -> bool {
        self.enabled && self.write_indices.matches(index) && !self.write_ignored.matches(user)
    }

    /// Whether a change by `user` to the security configuration is recorded (`internal_config`).
    #[must_use]
    pub fn writes_internal(&self, user: &str) -> bool {
        self.enabled && self.internal_config && !self.write_ignored.matches(user)
    }

    /// Whether reads by `user` may be recorded at all: some fields are watched, and `user` is not ignored.
    #[must_use]
    pub fn reads(&self, user: &str) -> bool {
        self.enabled && !self.read_fields.is_empty() && !self.read_ignored.matches(user)
    }

    /// Whether `field` (a flattened name such as `address.city` or `tags[0]`) is watched in `index`.
    #[must_use]
    pub fn watches(&self, index: &str, field: &str) -> bool {
        self.read_fields
            .iter()
            .any(|(indices, fields)| indices.matches(index) && fields.matches(field))
    }

    /// The watched fields of document `source` in `index`, flattened, with their values as text.
    #[must_use]
    pub fn read_fields(&self, index: &str, source: &Json) -> Vec<(String, String)> {
        let mut fields = Vec::new();
        flatten(&mut fields, None, source);
        fields.retain(|(name, _)| self.watches(index, name));
        fields
    }

    /// The fields of a `COMPLIANCE_DOC_READ` event (`logDocumentRead`) for document `id` of `index` read with the
    /// watched `fields`.
    pub fn add_read(&self, event: &mut Event, index: &str, id: &str, fields: &[(String, String)]) {
        add_document(event, index, id);
        let body = if self.read_metadata_only {
            let names = fields
                .iter()
                .map(|(name, _)| Json::from(name.as_str()))
                .collect();
            Json::Object(vec![("field_names".to_owned(), Json::Array(names))])
        } else {
            Json::Object(
                fields
                    .iter()
                    .map(|(name, value)| (name.clone(), Json::from(value.as_str())))
                    .collect(),
            )
        };
        event.set("audit_request_body", body.to_text());
    }

    /// The fields of a `COMPLIANCE_DOC_WRITE` event (`logDocumentWritten`, `logDocumentDeleted`).
    pub fn add_write(&self, event: &mut Event, written: &Written<'_>) {
        add_document(event, written.index, written.id);
        event.set("audit_trace_shard_id", written.shard);
        if let Some(version) = written.version {
            event.set("audit_compliance_doc_version", version);
        }
        event.set("audit_compliance_operation", written.operation.name());
        let parse = |source: Option<&str>| source.and_then(|text| Json::parse(text).ok());
        let empty = || Json::Object(Vec::new());
        let deleted = written.operation == Operation::Delete;
        if self.write_detail == WriteDetail::Diff {
            let before = parse(written.before).unwrap_or_else(empty);
            let after = parse(written.after).unwrap_or_else(empty);
            let patch = internal::redact(written.index, written.id, diff(&before, &after, deleted));
            event.set("audit_compliance_diff_is_noop", patch.is_empty());
            if !patch.is_empty() {
                event.set("audit_compliance_diff_content", patch);
            }
        } else if self.write_detail == WriteDetail::Source {
            let shown = if deleted {
                written.before
            } else {
                written.after
            };
            if let Some(source) = parse(shown) {
                let text = internal::redact(written.index, written.id, source.to_text());
                event.set("audit_request_body", text);
            }
        }
    }
}

fn add_document(event: &mut Event, index: &str, id: &str) {
    event.set("audit_trace_indices", vec![index]);
    event.set("audit_trace_resolved_indices", vec![index]);
    event.set("audit_trace_doc_id", id);
}

/// `JsonFlattener.flattenAsMap`: every leaf, and every empty object or array, under its path: `a.b` for a field of an
/// object, `a[0]` for an array element, `["a.b"]` for a key with a dot.
fn flatten(fields: &mut Vec<(String, String)>, path: Option<&str>, value: &Json) {
    match value {
        Json::Object(entries) if !entries.is_empty() => {
            for (key, value) in entries {
                let step = if key.contains('.') {
                    format!("[\"{key}\"]")
                } else {
                    key.clone()
                };
                let name = match path {
                    None => step,
                    Some(parent) if step.starts_with('[') => format!("{parent}{step}"),
                    Some(parent) => format!("{parent}.{step}"),
                };
                flatten(fields, Some(&name), value);
            }
        }
        Json::Array(values) if !values.is_empty() => {
            for (position, value) in values.iter().enumerate() {
                let name = format!("{}[{position}]", path.unwrap_or_default());
                flatten(fields, Some(&name), value);
            }
        }
        leaf => {
            let Some(path) = path else { return };
            let text = match leaf {
                Json::String(text) => text.clone(),
                other => other.to_text(),
            };
            fields.push((path.to_owned(), text));
        }
    }
}

#[cfg(test)]
mod tests;
