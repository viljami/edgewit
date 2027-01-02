//! The clauses of the queries that hold no other.

use super::{
    super::{compile::text, intervals, query::Query, showing::Showing},
    Counter,
};
use crate::{
    fields,
    mapping::{FieldType, Seeks},
};

impl Counter<'_> {
    /// The leaves of a query that holds no other.
    pub(super) fn leaf(&self, query: &Query) -> usize {
        match query {
            Query::Terms { values, .. } if values.is_empty() => 0,
            Query::Term { field, .. } | Query::Terms { field, .. } | Query::Geo { field, .. } => {
                self.values(field)
            }
            Query::TermsSet(query) => query.values.len() * self.values(&query.field),
            Query::Range(range) => self.values(&range.field),
            Query::InBitmap(query) => self.values(&query.field).min(1),
            Query::Shape(query) => self.values(&query.field),
            Query::Exists { field, .. } | Query::Showing(Showing { field, .. }) => {
                self.values(field).min(1)
            }
            Query::TermPattern(query) => self.values(&query.field).min(1),
            Query::PhrasePrefix(query) => {
                let words = self.tokens(
                    &query.field,
                    query.analyzer.as_deref(),
                    &query.query,
                    Seeks::Phrase,
                );
                words.map_or(0, |words| words.len())
            }
            // Lucene counts each place of a phrase that may have several words at one.
            Query::Places(query)
                if query.max_expansions.is_some()
                    || query.places.iter().any(|place| place.words.len() > 1) =>
            {
                query.places.len()
            }
            Query::Spans(query) => query.span.leaves(),
            Query::Span(query) => query.rule.leaves(),
            Query::Intervals(query) => intervals::leaves(self.ctx.mappings, query),
            Query::ParentId(_) => 2,
            Query::CombinedWord(query) => query.fields.len(),
            Query::Blended(query) => query.words.len() * query.fields.len(),
            Query::MatchPhrase(query) => {
                let words = self.tokens(
                    &query.field,
                    query.analyzer.as_deref(),
                    &text(&query.query),
                    Seeks::Phrase,
                );
                words.map_or_else(|| self.values(&query.field), |words| words.len().min(1))
            }
            _ => 1,
        }
    }

    /// The leaves of a query for values of `field`: none without the field.
    pub(super) fn values(&self, field: &str) -> usize {
        match fields::lookup(self.ctx.mappings, field) {
            None | Some(FieldType::Object(_)) => 0,
            Some(FieldType::Keyword | FieldType::Text(_) | FieldType::Boolean) => 1,
            Some(_) => 2,
        }
    }
}
