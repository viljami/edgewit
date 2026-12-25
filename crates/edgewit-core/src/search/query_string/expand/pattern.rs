//! The patterns of a `query_string`: `lam*`, `l?mp` and `/lam.+/`.

use super::Expander;
use crate::{
    analysis::Analyzer,
    fields,
    mapping::FieldType,
    search::{
        query::Query,
        runs,
        term_pattern::{Kind, TermPattern},
    },
};

impl Expander<'_> {
    /// A wildcard pattern on each field it may reach.
    pub(super) fn pattern(
        &self,
        field: Option<&str>,
        pattern: &str,
        boost: f32,
    ) -> Result<Query, String> {
        if !self.query.allow_leading_wildcard && pattern.starts_with(['*', '?']) {
            return Err("'*' or '?' not allowed as first character in WildcardQuery".to_owned());
        }
        Ok(self.terms(field, Kind::Wildcard, pattern, boost))
    }

    /// A wildcard pattern or a regular expression on each field it may reach; on text it is normalized by
    /// the query's analyzer, or the field's. A field that is neither `keyword` nor `text` fails the query, unless
    /// it is lenient.
    pub(super) fn terms(
        &self,
        field: Option<&str>,
        kind: Kind,
        pattern: &str,
        boost: f32,
    ) -> Query {
        let patterns = self
            .weighted(field, |kind| {
                !matches!(kind, FieldType::GeoPoint | FieldType::GeoShape(_))
            })
            .into_iter()
            .map(|(name, weight)| {
                let value = match fields::lookup(self.mappings, &name) {
                    Some(FieldType::Text(text)) => normalize(&self.analyzer(text), kind, pattern),
                    _ => pattern.to_owned(),
                };
                let pattern = TermPattern {
                    kind,
                    value,
                    field: name,
                    case_insensitive: false,
                    rewrite: self.query.rewrite,
                    boost: boost * weight,
                };
                let start = runs::open_ended(pattern.clone());
                // Without a method OpenSearch weighs the start of a word here.
                let found = match (&self.query.simple, self.query.rewrite) {
                    (None, None) => runs::weighed(self.mappings, &start),
                    _ => runs::starting(self.mappings, &start),
                };
                // OpenSearch asks for the start of a word as `prefix` does.
                let pattern = match pattern.rewrite {
                    Some(_) => start,
                    None => pattern,
                };
                found.unwrap_or(Query::TermPattern(pattern))
            })
            .collect();
        self.best_of(patterns)
    }
}

/// `pattern` in the letters of `analyzer`'s tokens; a wildcard pattern piece by piece between its wildcards.
fn normalize(analyzer: &Analyzer, kind: Kind, pattern: &str) -> String {
    if kind != Kind::Wildcard {
        return analyzer.normalize(pattern);
    }
    pattern
        .split_inclusive(['*', '?'])
        .map(|piece| {
            let text = piece.trim_end_matches(['*', '?']);
            analyzer.normalize(text) + &piece[text.len()..]
        })
        .collect()
}
