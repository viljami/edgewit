//! A query on the objects of a `nested` field, answered from their own columns ([`crate::search::column::objects`]).

use tantivy::DocId;

use super::{
    check::{Known, check},
    plain::plain,
    segment::{Resolved, resolved},
};
use crate::search::{column::Columns, compile::Context, query::Query};

/// The query on the objects of a segment.
pub struct Asked {
    check: Resolved,
    columns: Vec<Columns>,
}

impl Asked {
    /// That of `query` on the objects at `path`, whose columns `open` gives by the names of the fields. `None` when columns
    /// cannot answer it, or when it has an error.
    ///
    /// # Errors
    ///
    /// Those of `open`.
    pub fn of(
        ctx: &Context<'_>,
        path: &str,
        query: &Query,
        open: impl Fn(&str) -> tantivy::Result<Option<Columns>>,
    ) -> tantivy::Result<Option<Self>> {
        let mut known = Known::default();
        let query = plain(ctx, query);
        let Some(query) = query.and_then(|query| check(ctx, path, &query, &mut known)) else {
            return Ok(None);
        };
        if !known.texts.is_empty() || !known.inside.is_empty() {
            return Ok(None);
        }
        let columns = known.fields.iter().map(|field| open(field));
        let columns = columns.collect::<tantivy::Result<Option<Vec<Columns>>>>()?;
        let Some(columns) = columns else {
            return Ok(None);
        };
        Ok(Some(Self {
            check: resolved(&query, &columns)?,
            columns,
        }))
    }

    /// Whether the query matches `object`.
    #[must_use]
    pub fn has(&self, object: DocId) -> bool {
        self.is_met(&self.check, object)
    }

    fn is_met(&self, check: &Resolved, object: DocId) -> bool {
        match check {
            Resolved::Every => true,
            Resolved::Value(field, tests) => tests.any(&self.columns[*field], object),
            // No query with one gets here.
            Resolved::Text(_) | Resolved::Inside(_) => false,
            Resolved::All(checks) => checks.iter().all(|check| self.is_met(check, object)),
            Resolved::Any(checks) => checks.iter().any(|check| self.is_met(check, object)),
            Resolved::Least(least, checks) => {
                let met = checks.iter().filter(|check| self.is_met(check, object));
                met.count() >= *least
            }
            Resolved::Not(check) => !self.is_met(check, object),
        }
    }
}
