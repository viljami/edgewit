//! Which group of a `collapse` a document is in: the value of the field, read from its column.

use std::sync::Arc;

use serde_json::Value;
use tantivy::{DocId, SegmentReader};

use super::Collapse;
use crate::{
    aggs::{
        Agg,
        plan::{self, Plan},
        render::shown_key,
        request::{AggKind, Source},
        values::{Key, Typed, Val},
    },
    catalog::IndexMeta,
    error::IndexError,
    fields,
    mapping::FieldType,
    search::{column::Columns, derived},
};

/// How a shard reads the groups of its documents.
#[derive(Debug, Clone)]
pub struct Groups {
    kind: AggKind,
    plan: Plan,
}

impl Groups {
    /// The groups of `collapse` on the index of `meta`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a field that is not mapped, or not a `keyword` or a number.
    pub fn of(meta: &IndexMeta, collapse: &Collapse) -> Result<Self, IndexError> {
        check_field(meta, &collapse.field)?;
        let agg = Agg {
            name: String::new(),
            kind: AggKind::Terms {
                size: 0,
                min_doc_count: 0,
                order: Vec::new(),
                options: Box::default(),
            },
            source: Source {
                field: Some(meta.mappings.target(&collapse.field).into_owned()),
                ..Source::default()
            },
            subs: Vec::new(),
            meta: None,
        };
        let plan = plan::resolve(
            std::slice::from_ref(&agg),
            &meta.mappings,
            meta.masked_fields.as_ref(),
        )?
        .remove(0);
        Ok(Self {
            kind: agg.kind,
            plan,
        })
    }

    /// The value of the group `key` as the hit shows it; `null` for the documents without one.
    #[must_use]
    pub fn shown(&self, key: &Key) -> Value {
        let (value, text) = shown_key(&self.kind, &self.plan, key);
        match text {
            Some(text) if self.plan.typed == Typed::Bool => Value::Bool(text == "true"),
            _ => value,
        }
    }
}

/// The groups of the documents of a segment.
pub struct SegmentGroups {
    groups: Arc<Groups>,
    columns: Columns,
    values: Vec<Val>,
}

impl SegmentGroups {
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn open(groups: &Arc<Groups>, reader: &SegmentReader) -> tantivy::Result<Self> {
        Ok(Self {
            groups: Arc::clone(groups),
            columns: groups.plan.columns(reader)?,
            values: Vec::new(),
        })
    }

    /// The group of `doc`, by its least value. A text is its place among those of the segment until it is [`named`](Self::named).
    pub fn of(&mut self, doc: DocId) -> Key {
        if let Some(column) = self.columns.only_text()
            && matches!(self.groups.plan.typed, Typed::Keyword | Typed::Ip)
        {
            return column.term_ords(doc).min().map_or(Key::Nothing, Key::Big);
        }
        self.groups
            .plan
            .values(&self.columns, doc, &mut self.values);
        self.values
            .iter()
            .map(Val::key)
            .min()
            .unwrap_or(Key::Nothing)
    }

    /// `key`, a group of this segment, as the other segments know it.
    #[must_use]
    pub fn named(&self, key: Key) -> Key {
        match (self.columns.only_text(), &key) {
            (Some(column), Key::Big(place)) => {
                let mut text = String::new();
                // A text that cannot be read is empty.
                let _ = column.ord_to_str(*place, &mut text);
                Key::Text(text.into())
            }
            _ => key,
        }
    }
}

/// Refuses a field that the index of `meta` does not map as a `keyword` or a number, with OpenSearch's reasons.
fn check_field(meta: &IndexMeta, field: &str) -> Result<(), IndexError> {
    let mappings = &meta.mappings;
    if derived::is_one(mappings, field) {
        return Err(refused(field));
    }
    let Some(kind) = fields::lookup(mappings, field) else {
        return Err(IndexError::illegal_argument(format!(
            "no mapping found for `{field}` in order to collapse on"
        )));
    };
    let is_refused = matches!(
        kind,
        FieldType::Text(_)
            | FieldType::Object(_)
            | FieldType::Completion(_)
            | FieldType::Binary(_)
            | FieldType::Hll(_)
            | FieldType::RankFeature
            | FieldType::RankFeatures
            | FieldType::SparseVector
            | FieldType::Percolator
            | FieldType::Knn(_)
            | FieldType::DateNanos(_)
            | FieldType::GeoPoint
            | FieldType::GeoShape(_)
            | FieldType::XyPoint
            | FieldType::XyShape(_)
            | FieldType::Range(_)
    );
    if is_refused
        || fields::is_reserved(field)
        || mappings.is_joined(field)
        || mappings.is_version(&mappings.target(field))
    {
        return Err(refused(field));
    }
    if !mappings.has_doc_values(&mappings.target(field)) {
        return Err(IndexError::illegal_argument(format!(
            "cannot collapse on field `{field}` without `doc_values`"
        )));
    }
    Ok(())
}

fn refused(field: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "unknown type for collapse field `{field}`, only keywords and numbers are accepted"
    ))
}
