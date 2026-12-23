//! `adjacency_matrix`: the documents each of some filters matches, and those each two of them share.
//! [`super::filter`] collects them.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/adjacency-matrix/>

use super::{
    body::{flag, mistyped, refused, text, unknown},
    request::{Agg, AggKind},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    search::query::{self, Bool, Query},
    settings::Limits,
};

const NAME: &str = "adjacency_matrix";

#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    /// The filters by name, in the order of the names.
    pub filters: Vec<(String, Query)>,
    pub separator: String,
    /// `show_only_intersecting`: no buckets of one filter.
    pub only_pairs: bool,
}

/// A bucket's filters: one, or two that share documents.
pub type Pair = (usize, Option<usize>);

/// Parses the body `node` of the aggregation `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid parameter, `illegal_state_exception` without
/// filters, and those of the queries.
pub(super) fn parse(called: &str, node: &Node) -> Result<AggKind, IndexError> {
    let (mut filters, mut separator, mut only_pairs) = (Vec::new(), "&".to_owned(), false);
    for field in node.fields().unwrap_or_default() {
        match (field.name.as_str(), &field.value.kind) {
            ("filters", Kind::Object(named)) => {
                filters = named
                    .iter()
                    .map(|entry| Ok((entry.name.clone(), filter(field, entry)?)))
                    .collect::<Result<_, IndexError>>()?;
                filters.sort_by(|a, b| a.0.cmp(&b.0));
            }
            ("filters", Kind::Array(_)) => {
                let why =
                    "[filters] doesn't support arrays. Use a single object with multiple fields.";
                let cause = IndexError::illegal_argument(why);
                return Err(refused(NAME, field, field.value.pos, cause));
            }
            ("filters", _) => return Err(mistyped(NAME, field)),
            ("separator", _) => separator = text(NAME, field)?,
            ("show_only_intersecting", _) => only_pairs = flag(NAME, field)?,
            _ => return Err(unknown(NAME, field)),
        }
    }
    if filters.is_empty() {
        return Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!("[{called}] is missing : filters parameter"),
        ));
    }
    Ok(AggKind::Adjacency(Box::new(Matrix {
        filters,
        separator,
        only_pairs,
    })))
}

/// The query of `entry`, one of `filters`.
fn filter(filters: &Field, entry: &Field) -> Result<Query, IndexError> {
    let parsed = match entry.value.fields() {
        Some(_) => query::parse(&entry.value),
        None => Err(IndexError::parsing(
            "[_na] query malformed, must start with start_object",
            entry.value.pos,
        )),
    };
    parsed.map_err(|cause| {
        let pos = cause.position().unwrap_or(entry.value.pos);
        let what = format!("failed to parse field [{}]", entry.name);
        let named = IndexError::x_content(pos, "filters", &what, Some(cause));
        refused(NAME, filters, pos, named)
    })
}

/// Refuses an `adjacency_matrix` with more filters than the index allows.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check(agg: &Agg, limits: &Limits) -> Result<(), IndexError> {
    let AggKind::Adjacency(matrix) = &agg.kind else {
        return Ok(());
    };
    let (count, limit) = (matrix.filters.len(), limits.max_adjacency_filters());
    if count > limit {
        return Err(IndexError::illegal_argument(format!(
            "Number of filters is too large, must be less than or equal to: [{limit}] but was [{count}].This limit can be \
             set by changing the [index.max_adjacency_matrix_filters] index level setting."
        )));
    }
    Ok(())
}

impl Matrix {
    /// Every bucket there may be.
    pub fn pairs(&self) -> impl Iterator<Item = Pair> {
        let count = self.filters.len();
        let ones = (0..count).filter(|_| !self.only_pairs);
        let twos = (0..count).flat_map(move |a| (a + 1..count).map(move |b| (a, Some(b))));
        ones.map(|a| (a, None)).chain(twos)
    }

    /// The key of a bucket.
    #[must_use]
    pub fn key(&self, (one, other): Pair) -> String {
        let name = |place: usize| self.filters[place].0.as_str();
        match other {
            None => name(one).to_owned(),
            Some(other) => format!("{}{}{}", name(one), self.separator, name(other)),
        }
    }

    /// The query of the documents in the bucket `key`: two pairs may have one key.
    #[must_use]
    pub fn query(&self, key: &str) -> Query {
        let of = |place: usize| self.filters[place].1.clone();
        let pairs = self.pairs().filter(|pair| self.key(*pair) == key);
        let queries = pairs.map(|(one, other)| {
            let filter = std::iter::once(one).chain(other).map(of).collect();
            Query::Bool(Bool {
                filter,
                boost: 1.0,
                ..Bool::default()
            })
        });
        Query::Bool(Bool {
            should: queries.collect(),
            boost: 1.0,
            ..Bool::default()
        })
    }
}

#[cfg(test)]
mod tests;
