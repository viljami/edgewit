//! Which objects a list asks for, and the search that finds them.

use axum::http::StatusCode;
use edgewit_core::error::IndexError;
use serde_json::{Value, json};

use super::{refused, shape::types};
use crate::{error::OpenSearchError, params};

/// The parameters of a list, besides those that filter.
const PLAIN: [&str; 6] = [
    "objectIdList",
    "objectType",
    "sortField",
    "sortOrder",
    "fromIndex",
    "maxItems",
];

/// The times that every object has.
pub(super) const TIMES: [&str; 2] = ["lastUpdatedTimeMs", "createdTimeMs"];

/// All parameters of a list.
pub(super) fn parameters() -> Vec<&'static str> {
    [&PLAIN[..], &TIMES, &["name", "query"]].concat()
}

/// What a list asks for.
#[derive(Debug)]
pub(super) struct Asked {
    /// Only these types, `none` for a name that is no type. All when empty.
    types: Vec<&'static str>,
    sort: Option<String>,
    order: &'static str,
    pub from: i64,
    most: i64,
    /// The filters, by the names of their parameters.
    filters: Vec<(&'static str, String)>,
}

impl Asked {
    /// What the parameters `query` ask for; as many as `most` when they do not say how many.
    pub fn read(query: &[(String, String)], most: i64) -> Result<Self, OpenSearchError> {
        let last = |name| params::last(query, name);
        // As Java reads them, a number that is none counts as not given.
        let number = |name, default| {
            let number = last(name).and_then(|text| text.parse::<i32>().ok());
            number.map_or(default, i64::from)
        };
        let mut chosen: Vec<&'static str> = Vec::new();
        if let Some(names) = last("objectType") {
            let names: Vec<&str> = names.split(',').collect();
            chosen.extend(types().filter(|kind| names.contains(kind)));
            if names.iter().any(|name| !chosen.contains(name)) {
                chosen.push("none");
            }
        }
        let filters = [TIMES[0], TIMES[1], "name", "query"];
        let filters = filters
            .into_iter()
            .filter_map(|name| Some((name, last(name)?.to_owned())));
        Ok(Self {
            types: chosen,
            sort: last("sortField").map(str::to_owned),
            order: order(last("sortOrder"))?,
            from: number("fromIndex", 0),
            most: number("maxItems", most),
            filters: filters.collect(),
        })
    }

    /// Checks the numbers.
    pub fn validate(&self) -> Result<(), IndexError> {
        let wrong = [
            (self.from < 0, "fromIndex is -ve"),
            (self.most <= 0, "maxItems is not +ve"),
        ];
        let wrong = wrong.into_iter().filter(|(is_wrong, _)| *is_wrong);
        let wrong: Vec<String> = wrong.map(|(_, why)| why.to_owned()).collect();
        if wrong.is_empty() {
            return Ok(());
        }
        Err(IndexError::validations(&wrong))
    }

    /// The search of the objects of `tenant`, of which the document names one of `access`, unless that is empty.
    pub fn search(&self, tenant: &str, access: &[String]) -> Result<Value, OpenSearchError> {
        let mut filter = vec![json!({"term": {"tenant": tenant}})];
        if !access.is_empty() {
            filter.push(json!({"terms": {"access": access}}));
        }
        let mut should: Vec<Value> = self
            .types
            .iter()
            .map(|kind| json!({"exists": {"field": kind}}))
            .collect();
        let all: Vec<&str> = if self.types.is_empty() {
            types().collect()
        } else {
            self.types.clone()
        };
        let names = || all.iter().map(|kind| format!("{kind}.name"));
        for (name, value) in &self.filters {
            match *name {
                "query" => {
                    let fields: Vec<String> = names().collect();
                    filter.push(json!({"query_string": {"query": value, "fields": fields}}));
                }
                // It is one more of the conditions of which one is enough, next to the types: OpenSearch does it so.
                "name" => {
                    let matching = |field: String| json!({"match": {field: {"query": value, "operator": "and"}}});
                    should.extend(names().map(matching));
                }
                time => filter.push(within(time, value)?),
            }
        }
        let mut query = json!({"filter": filter});
        if !should.is_empty() {
            query["should"] = should.into();
            query["minimum_should_match"] = json!(1);
        }
        Ok(json!({
            "query": {"bool": query}, "sort": self.sorted()?, "from": self.from, "size": self.most,
        }))
    }

    /// The fields to sort by. By `name` without a type there are none: the search leaves the order open.
    fn sorted(&self) -> Result<Vec<Value>, OpenSearchError> {
        let sort = self.sort.as_deref().unwrap_or(TIMES[0]);
        let fields = if TIMES.contains(&sort) {
            vec![sort.to_owned()]
        } else if sort == "name" {
            let fields = self.types.iter().map(|kind| format!("{kind}.name.keyword"));
            fields.collect()
        } else {
            return Err(unacceptable(format!("Field {sort} not acceptable")));
        };
        let sorted = fields
            .into_iter()
            .map(|field| json!({field: {"order": self.order}}));
        Ok(sorted.collect())
    }
}

fn unacceptable(reason: String) -> OpenSearchError {
    refused(StatusCode::NOT_ACCEPTABLE, reason)
}

/// The order `name`, whatever its case.
fn order(name: Option<&str>) -> Result<&'static str, IndexError> {
    let name = name.unwrap_or("asc").to_uppercase();
    match name.as_str() {
        "ASC" => Ok("asc"),
        "DESC" => Ok("desc"),
        _ => Err(IndexError::illegal_argument(format!(
            "No enum constant org.opensearch.search.sort.SortOrder.{name}"
        ))),
    }
}

/// The filter for the time `field`: `value` is one, or the first and the last with `..` between them.
fn within(field: &str, value: &str) -> Result<Value, OpenSearchError> {
    let ends: Vec<&str> = value.split("..").collect();
    match ends.as_slice() {
        [_] => Ok(json!({"term": {field: value}})),
        [from, to] => Ok(json!({"range": {field: {"gte": from, "lte": to}}})),
        _ => Err(unacceptable(format!(
            "Invalid Range format {value}, allowed format 'exact' or 'from..to'"
        ))),
    }
}

#[cfg(test)]
mod tests;
