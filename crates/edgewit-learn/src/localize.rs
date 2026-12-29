//! Which groups of documents a change comes from: a metric is compared between a first stretch of time and later ones, and
//! where it differs, between the groups that some fields make.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/algorithms/#localization>

use serde_json::{Map, Value, json};

use crate::{
    Fault,
    parameters::{self, long, whole},
};

mod groups;
pub use groups::Groups;

/// How many stretches of time are compared at most, the first one included.
const STRETCHES: i64 = 8;

/// How much a metric has to change to be looked at.
const CHANGE: f64 = 0.01;

/// How many groups an answer may show for a stretch.
const MOST: i32 = 10_000;

/// How many groups one search finds.
const PAGE: usize = 1000;

/// A stretch of time from its first to its last millisecond.
pub type Stretch = (i64, i64);

/// What a request asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub index: String,
    /// The fields whose values make the groups.
    attributes: Vec<String>,
    /// The metrics by name.
    pub metrics: Vec<(String, Value)>,
    time: String,
    start: i64,
    end: i64,
    /// How long a stretch is at least.
    least: i64,
    /// How many groups are shown.
    most: usize,
    /// When the change began, when it is known.
    since: Option<i64>,
    filter: Option<Value>,
}

type Fields<'a> = Option<&'a Map<String, Value>>;

fn list<'a>(fields: Fields<'a>, name: &str) -> Result<&'a [Value], Fault> {
    match fields.and_then(|fields| fields.get(name)) {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(other) => Err(Fault::token("START_ARRAY", other)),
    }
}

/// The text `name`, which has to be there.
fn named(fields: Fields, name: &str) -> Result<String, Fault> {
    parameters::text(fields, name)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| Fault::argument(format!("The field [{name}] is required")))
}

fn metrics(fields: Fields) -> Result<Vec<(String, Value)>, Fault> {
    let mut metrics: Vec<(String, Value)> = Vec::new();
    for item in list(fields, "aggregations")? {
        let Value::Object(named) = item else {
            return Err(Fault::token("START_OBJECT", item));
        };
        for (name, metric) in named {
            if metrics.iter().any(|(known, _)| known == name) {
                let why = format!("Two sibling aggregations cannot have the same name: [{name}]");
                return Err(Fault::argument(why));
            }
            metrics.push((name.clone(), metric.clone()));
        }
    }
    if metrics.is_empty() {
        return Err(Fault::argument("The field [aggregations] is required"));
    }
    Ok(metrics)
}

impl Request {
    /// Reads the body of a request.
    ///
    /// # Errors
    ///
    /// Something is missing or has the wrong type.
    pub fn read(body: &Value) -> Result<Self, Fault> {
        let fields = parameters::read(Some(body))?;
        let filter = fields.and_then(|fields| fields.get("filter_query"));
        if let Some(other) = filter.filter(|filter| !filter.is_object()) {
            return Err(Fault::token("START_OBJECT", other));
        }
        let attributes = list(fields, "attribute_field_names")?.iter();
        let attributes: Vec<String> = attributes
            .map(|name| {
                name.as_str()
                    .map_or_else(|| name.to_string(), str::to_owned)
            })
            .collect();
        if attributes.is_empty() {
            let why = "The field [attribute_field_names] is required";
            return Err(Fault::argument(why));
        }
        let most = whole(fields, "num_outputs")?.unwrap_or_default();
        if !(1..=MOST).contains(&most) {
            let why = format!("The field [num_outputs] has to be from 1 to {MOST}");
            return Err(Fault::argument(why));
        }
        let least = long(fields, "min_time_interval")?.unwrap_or_default();
        if least < 1 {
            let why = "The field [min_time_interval] has to be more than 0";
            return Err(Fault::argument(why));
        }
        Ok(Self {
            index: named(fields, "index_name")?,
            attributes,
            metrics: metrics(fields)?,
            time: named(fields, "time_field_name")?,
            start: long(fields, "start_time")?.unwrap_or_default(),
            end: long(fields, "end_time")?.unwrap_or_default(),
            least,
            most: most.unsigned_abs().try_into().unwrap_or(usize::MAX),
            since: long(fields, "anomaly_start_time")?,
            filter: filter.cloned(),
        })
    }

    /// The stretches of time: the first one is what the others are compared with.
    ///
    /// # Errors
    ///
    /// There is no time for two.
    pub fn stretches(&self) -> Result<Vec<Stretch>, Fault> {
        let length = self.end.saturating_sub(self.start);
        if length < self.least.saturating_mul(2) {
            return Err(Fault::argument("Time range is too short"));
        }
        let (first, next, step, count) = if let Some(since) = self.since {
            let length = self.end.saturating_sub(since).max(self.least);
            let count = (length / self.least).min(STRETCHES - 1);
            let step = length / count;
            let first = self.start.min(since.saturating_sub(step));
            (first, since, step, count)
        } else {
            let count = (length / self.least).min(STRETCHES);
            let step = length / count;
            (self.start, self.start.saturating_add(step), step, count - 1)
        };
        let later = (0..count).map(|at| next.saturating_add(at * step));
        let starts = std::iter::once(first).chain(later);
        Ok(starts
            .map(|start| (start, start.saturating_add(step)))
            .collect())
    }

    fn within(&self, (start, end): Stretch) -> Value {
        json!({"range": { self.time.as_str(): {"gte": start, "lte": end}}})
    }

    /// The documents of `stretches` that the request is about.
    fn query(&self, stretches: &[Stretch]) -> Value {
        let ranges: Vec<Value> = stretches.iter().map(|at| self.within(*at)).collect();
        let mut filters = vec![json!({"bool": {"should": ranges, "minimum_should_match": 1}})];
        filters.extend(self.filter.clone());
        json!({"bool": {"filter": filters}})
    }

    /// The `metric` in each of `stretches`, as an aggregation.
    fn each(&self, stretches: &[Stretch], (name, metric): &(String, Value)) -> Value {
        let filters: Vec<Value> = stretches.iter().map(|at| self.within(*at)).collect();
        json!({"stretches": {"filters": {"filters": filters}, "aggs": { name.as_str(): metric}}})
    }

    /// The search for the `metric` of all documents in each of `stretches`.
    #[must_use]
    pub fn overall(&self, stretches: &[Stretch], metric: &(String, Value)) -> Value {
        json!({"size": 0, "query": self.query(stretches), "aggs": self.each(stretches, metric)})
    }

    /// The search for the `metric` of the groups after the one with the key `after`, in each of `stretches`.
    #[must_use]
    pub fn grouped(
        &self,
        stretches: &[Stretch],
        metric: &(String, Value),
        after: Option<&Value>,
    ) -> Value {
        let sources = self.attributes.iter();
        let sources: Vec<Value> = sources
            .map(|name| json!({ name.as_str(): {"terms": {"field": name}}}))
            .collect();
        let mut composite = json!({"size": PAGE, "sources": sources});
        if let Some(after) = after {
            composite["after"] = after.clone();
        }
        let groups = json!({"composite": composite, "aggs": self.each(stretches, metric)});
        json!({"size": 0, "query": self.query(stretches), "aggs": {"groups": groups}})
    }
}

/// How many documents each stretch in `found` has, an answer with the aggregation of [`Request::overall`], and its metric
/// `name`: 0 where it has none.
///
/// # Errors
///
/// The metric is not one number.
pub fn values(found: &Value, name: &str) -> Result<Vec<(u64, f64)>, Fault> {
    let stretches = found["stretches"]["buckets"].as_array();
    let stretches = stretches.into_iter().flatten().map(|stretch| {
        let value = stretch[name].get("value").ok_or_else(|| {
            Fault::argument(format!("The aggregation [{name}] does not give one number"))
        })?;
        let count = stretch["doc_count"].as_u64().unwrap_or_default();
        Ok((count, value.as_f64().unwrap_or_default()))
    });
    stretches.collect()
}

impl Request {
    /// Which of `stretches`, where the metric has these `values`, differ from the first one, or are after the change began.
    #[must_use]
    pub fn changed(&self, stretches: &[Stretch], values: &[f64]) -> Vec<usize> {
        let Some(base) = values.first() else {
            return Vec::new();
        };
        let later = stretches.iter().zip(values).enumerate().skip(1);
        let changed = later.filter(|(_, ((_, end), value))| match self.since {
            Some(since) => *end > since,
            None => (1.0 - *value / base).abs() > CHANGE,
        });
        changed.map(|(at, _)| at).collect()
    }
}

#[cfg(test)]
mod tests;
