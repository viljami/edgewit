//! Whether an index can have a document that a query matches, by its mapping and its dates alone: the `index_filter` of
//! `_field_caps` (ADR 0301). Where OpenSearch's rewriting of the query does not end in one that finds nothing, it can.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/field-caps/>

use serde_json::{Map, Value, json};

use super::{
    compile::{in_every_document, leaves, text},
    metadata::{self, Names},
    query::{Query, Range},
    refused::Refused,
    term_pattern::{Kind, Matcher, TermPattern},
};
use crate::{
    catalog::IndexMeta,
    field_caps::is_metadata,
    fields::{self, INDEX},
    mapping::FieldType,
};

/// The queries that were asked of an index, each with whether it finds a document.
pub type Known = Vec<(Value, bool)>;

/// Whether a document of the index of `meta` can match `query`.
///
/// # Errors
///
/// The query to ask the index for the answer, when `known` does not have it yet.
pub fn can_match(query: &Query, meta: &IndexMeta, known: &Known) -> Result<bool, Value> {
    Index { meta, known }.can_match(query)
}

struct Index<'a> {
    meta: &'a IndexMeta,
    known: &'a Known,
}

impl Index<'_> {
    fn can_match(&self, query: &Query) -> Result<bool, Value> {
        Ok(match query {
            Query::MatchNone => false,
            Query::Ids { values, .. } => !values.is_empty(),
            Query::Terms { values, .. } if values.is_empty() => false,
            Query::Term { field, value, .. } => {
                self.has_one_of(query, field, std::slice::from_ref(value))
            }
            Query::Terms { field, values, .. } => self.has_one_of(query, field, values),
            Query::InBitmap(query) => self.has(&query.field),
            Query::TermPattern(pattern) => self.has_match(query, pattern),
            Query::Fuzzy(fuzzy) => fuzzy.fields.iter().any(|(field, _)| self.has(field)),
            Query::Refused(Refused {
                field: Some(field), ..
            }) => self.has(field),
            Query::Exists { field, .. } => {
                self.is_mapped(field)
                    || in_every_document(field)
                    || field.contains('*') && !leaves(&self.meta.mappings, field).is_empty()
            }
            Query::Range(range) => return self.reaches(range),
            Query::ConstantScore { filter, .. } => return self.can_match(filter),
            Query::Boosting(boosting) => return self.can_match(&boosting.positive),
            Query::FunctionScore(scored) => return self.can_match(&scored.query),
            Query::ScriptScore(scored) => return self.can_match(&scored.query),
            Query::Bool(bool) => {
                for clause in bool.must.iter().chain(&bool.filter) {
                    if !self.can_match(clause)? {
                        return Ok(false);
                    }
                }
                if !bool.must.is_empty() || !bool.filter.is_empty() || bool.should.is_empty() {
                    return Ok(true);
                }
                for clause in &bool.should {
                    if self.can_match(clause)? {
                        return Ok(true);
                    }
                }
                false
            }
            _ => true,
        })
    }

    /// Whether the index has the field at `path`.
    fn is_mapped(&self, path: &str) -> bool {
        is_metadata(path) || fields::mapped(&self.meta.mappings, path).is_some()
    }

    /// Whether the index has the field at `path`, and it is no object.
    fn has(&self, path: &str) -> bool {
        let field = fields::mapped(&self.meta.mappings, path);
        self.is_mapped(path) && !matches!(field, Some(FieldType::Object(_)))
    }

    /// The value that the field at `path` has in every document.
    fn constant(&self, path: &str) -> Option<&str> {
        let mappings = &self.meta.mappings;
        mappings.constant(fields::mapped(mappings, path)?, &mappings.target(path))
    }

    /// Whether `query`, on `_index`, finds the index.
    fn is_named(&self, query: &Query) -> bool {
        let named = metadata::rewritten(Names::of(self.meta), query);
        !matches!(named, Err(_) | Ok(Some(Query::MatchNone)))
    }

    fn has_one_of(&self, query: &Query, path: &str, values: &[Value]) -> bool {
        if path == INDEX {
            return self.is_named(query);
        }
        match self.constant(path) {
            Some(constant) => values.iter().any(|value| text(value) == constant),
            None => self.has(path),
        }
    }

    fn has_match(&self, query: &Query, pattern: &TermPattern) -> bool {
        match pattern.kind {
            // OpenSearch does not look at the field of a regular expression.
            Kind::Regexp(_) => true,
            _ if pattern.field == INDEX => self.is_named(query),
            _ => match self.constant(&pattern.field) {
                Some(constant) => {
                    Matcher::new(pattern).is_ok_and(|matcher| matcher.matches(constant))
                }
                None => self.has(&pattern.field),
            },
        }
    }

    /// Whether `range` can have a value of its field. Only dates are compared: it can unless every one lies before it,
    /// or every one after it.
    fn reaches(&self, range: &Range) -> Result<bool, Value> {
        if !self.has(&range.field) {
            return Ok(false);
        }
        let mappings = &self.meta.mappings;
        let is_date = matches!(
            fields::mapped(mappings, &range.field),
            Some(FieldType::Date(_) | FieldType::DateNanos(_))
        );
        if !is_date || !mappings.is_indexed(&range.field) {
            return Ok(true);
        }
        let sides = [
            [("gt", &range.gt), ("gte", &range.gte)],
            [("lt", &range.lt), ("lte", &range.lte)],
        ];
        for side in sides {
            if !self.finds(range, &side)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the index has a date in `range` with only the bounds of `side`.
    fn finds(&self, range: &Range, side: &[(&str, &Option<Value>)]) -> Result<bool, Value> {
        let given = side.iter().filter_map(|(name, bound)| {
            let bound = bound.as_ref()?;
            Some(((*name).to_owned(), bound.clone()))
        });
        let mut bounds: Map<String, Value> = given.collect();
        let field = self.meta.mappings.target(&range.field);
        let asked = if bounds.is_empty() {
            json!({"exists": {"field": field}})
        } else {
            if let Some(format) = &range.format {
                bounds.insert("format".to_owned(), json!(format));
            }
            bounds.insert("time_zone".to_owned(), json!(range.zone.id()));
            json!({"range": {&*field: bounds}})
        };
        let asked = match self.meta.mappings.nested_scope(&field) {
            Some(path) => json!({"nested": {"path": path, "query": asked}}),
            None => asked,
        };
        let known = self.known.iter().find(|(query, _)| *query == asked);
        known.map(|(_, found)| *found).ok_or(asked)
    }
}
