//! What a search takes from its matches after the query found them: `post_filter`, `min_score`, `terminate_after`, and
//! `indices_boost`, which multiplies their scores. ADR 0145.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::{borrow::Cow, collections::BTreeMap};

use super::{
    query::{self, Bool, Query},
    request::SearchRequest,
};
use crate::{
    catalog::Catalog,
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

/// The parts of a search body this module reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Narrow {
    /// Which matches are hits and count for the total. The aggregations still see the others.
    pub post_filter: Option<Query>,
    /// The least score a match needs to be a hit and to be aggregated.
    pub min_score: Option<f32>,
    /// How many hits each shard takes before it stops.
    pub terminate_after: Option<u64>,
    /// `indices_boost` as given: index names, aliases or patterns, and the boosts of their scores.
    pub indices_boost: Vec<(String, f32)>,
    /// The boost of each index by name ([`Narrow::resolve`]); not part of the body.
    pub boosts: BTreeMap<String, f32>,
}

impl Narrow {
    /// Finds the indices `indices_boost` names. The first entry that names an index counts.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception` for a name of nothing.
    pub fn resolve(&mut self, catalog: &Catalog) -> Result<(), IndexError> {
        self.boosts.clear();
        for (name, boost) in &self.indices_boost {
            for index in catalog.resolve(name)? {
                self.boosts.entry(index).or_insert(*boost);
            }
        }
        Ok(())
    }

    /// `query` with the boost of `index`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a boost below zero.
    pub fn boosted<'q>(&self, query: &'q Query, index: &str) -> Result<Cow<'q, Query>, IndexError> {
        match self.boosts.get(index) {
            Some(&boost) if boost < 0.0 => Err(IndexError::illegal_argument(format!(
                "boost must be a positive float, got {boost:?}"
            ))),
            Some(&boost) => Ok(Cow::Owned(Query::Bool(Bool {
                must: vec![query.clone()],
                boost,
                ..Bool::default()
            }))),
            None => Ok(Cow::Borrowed(query)),
        }
    }

    /// What of it a search of a bucket's documents needs: the matches the aggregations see, with their scores.
    #[must_use]
    pub fn of_bucket(&self) -> Self {
        Self {
            min_score: self.min_score,
            boosts: self.boosts.clone(),
            ..Self::default()
        }
    }

    /// What of it the hits inside a group of a `collapse` need: the boosts of the indices.
    #[must_use]
    pub fn of_group(&self) -> Self {
        Self {
            boosts: self.boosts.clone(),
            ..Self::default()
        }
    }

    /// Whether some matches are no hits, so that each has to be looked at.
    fn filters(&self) -> bool {
        self.post_filter.is_some() || self.min_score.is_some()
    }
}

impl SearchRequest {
    /// The query of the hits: `post_filter` is one more filter of it.
    #[must_use]
    pub fn hits_query(&self) -> Cow<'_, Query> {
        match &self.narrow.post_filter {
            None => Cow::Borrowed(&self.query),
            Some(filter) => Cow::Owned(Query::Bool(Bool {
                must: vec![self.query.clone()],
                filter: vec![filter.clone()],
                boost: 1.0,
                ..Bool::default()
            })),
        }
    }

    /// `terminated_early` in the answer: whether a shard `stopped` at `terminate_after`. Without one, OpenSearch says
    /// that it stopped collecting hits when it aggregates and needs none.
    #[must_use]
    pub fn terminated_early(&self, stopped: bool) -> Option<bool> {
        if self.narrow.terminate_after.is_some() {
            return Some(stopped);
        }
        // A `hybrid` always collects its matches.
        if self.hybrid.is_some() {
            return None;
        }
        let counts = self.track_total_hits.is_some() && self.narrow.filters();
        (self.size == 0 && self.aggs.is_some() && !counts).then_some(true)
    }
}

/// Reads `field` into `narrow` when it is one of its keys, and says whether it is.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` and `number_format_exception`, and those of a query.
pub fn read(narrow: &mut Narrow, field: &Field) -> Result<bool, IndexError> {
    match field.name.as_str() {
        "post_filter" => {
            if field.value.fields().is_none() {
                return Err(super::request::unknown_key(field));
            }
            narrow.post_filter = Some(query::parse(&field.value)?);
        }
        "min_score" => narrow.min_score = Some(number(field)?),
        "terminate_after" => {
            let limit = number::<f64>(field)?;
            // No document is taken for a number below zero, and 0 is no limit.
            narrow.terminate_after = (limit.trunc() != 0.0).then(|| whole(limit));
        }
        "indices_boost" => narrow.indices_boost = boosts(field)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `limit` without its fraction, 0 when it is below zero.
fn whole(limit: f64) -> u64 {
    format!("{:.0}", limit.trunc()).parse().unwrap_or(0)
}

/// A number, or a text that holds one.
fn number<T: std::str::FromStr>(field: &Field) -> Result<T, IndexError> {
    let text = match &field.value.kind {
        Kind::Number(number) => number.to_string(),
        Kind::String(text) => text.clone(),
        _ => return Err(super::request::unknown_key(field)),
    };
    text.trim()
        .parse()
        .map_err(|_| IndexError::number_format(&text))
}

/// `indices_boost`: an object, or a list of objects with one index each.
fn boosts(field: &Field) -> Result<Vec<(String, f32)>, IndexError> {
    match &field.value.kind {
        Kind::Object(names) => names.iter().map(boost).collect(),
        Kind::Array(items) => items.iter().map(one_boost).collect(),
        _ => Err(super::request::unknown_key(field)),
    }
}

fn one_boost(item: &Node) -> Result<(String, f32), IndexError> {
    let expected = |what: &str, within: &str, found: &str, pos| {
        let reason = format!("Expected [{what}] in [{within}] but found [{found}]");
        IndexError::parsing(reason, pos)
    };
    let Some(fields) = item.fields() else {
        return Err(expected("START_OBJECT", "null", item.token(), item.pos));
    };
    match fields {
        [] => Err(expected(
            "FIELD_NAME",
            "indices_boost",
            "END_OBJECT",
            item.pos,
        )),
        [only] => boost(only),
        [_, second, ..] => Err(expected(
            "END_OBJECT",
            "indices_boost",
            "FIELD_NAME",
            second.pos,
        )),
    }
}

fn boost(field: &Field) -> Result<(String, f32), IndexError> {
    let Kind::Number(number) = &field.value.kind else {
        return Err(IndexError::parsing(
            format!(
                "Expected [VALUE_NUMBER] in [indices_boost] but found [{}]",
                field.value.token()
            ),
            field.value.pos,
        ));
    };
    let boost = number.to_string().parse().unwrap_or(1.0);
    Ok((field.name.clone(), boost))
}

#[cfg(test)]
mod tests;
