//! Which entities of a forecaster are expected to have the highest or lowest values, or the surest or vaguest forecasts.

use serde_json::{Map, Value, json};

use crate::{Refusal, definition::Definition, fields::Fields};

/// How many entities are shown, usually and at most.
const SIZE: i64 = 5;
const MOST: i64 = 50;

/// The name of the aggregation with a bucket for each entity, and of what shows the entity of one.
const BUCKETS: &str = "term_agg";
const ONE: &str = "_one";

/// Names the value that the results of an entity have in a category, as OpenSearch does.
const CATEGORY: &str = "String value = null;if (params == null || params._source == null || params._source.entity == null) \
    {return \"\"}for (item in params._source.entity) {if (item[\"name\"] == params[\"categoryField\"]) \
    {value = item['value'];break;}}return value;";

/// A metric of each bucket: its name, its aggregation, and whether the lowest come first.
type Metric = (String, Value, bool);

/// Which are wanted.
#[derive(Debug, Clone, PartialEq)]
pub struct TopForecasts {
    forecaster: String,
    /// The trial whose forecasts count; `None` for those of documents that came in.
    task: Option<String>,
    /// The category to part them by, when it is not all of them.
    category: Option<String>,
    /// What the forecasts have to match besides.
    filter: Option<Value>,
    /// What to order the buckets by, the first first.
    metrics: Vec<Metric>,
    size: i64,
    /// The `data_end_time` of the forecasts, from the first to before the last.
    range: (i64, i64),
}

fn invalid(reason: &str) -> Refusal {
    Refusal {
        kind: "action_request_validation_exception",
        ..Refusal::bad(format!("Validation Failed: 1: {reason};"))
    }
}

/// The one of `known` that the field `name` names.
fn named<'a>(
    fields: &Fields,
    (name, class): (&str, &str),
    known: &[&'a str],
) -> Result<Option<&'a str>, Refusal> {
    let Some(text) = fields.text(name)? else {
        return Ok(None);
    };
    let text = text.to_uppercase();
    let found = known.iter().find(|known| **known == text);
    let unknown = || {
        Refusal::bad(format!(
            "No enum constant org.opensearch.forecast.{class}.{text}"
        ))
    };
    found.copied().map(Some).ok_or_else(unknown)
}

const QUERIES: [&str; 5] = [
    "MIN_CONFIDENCE_INTERVAL_WIDTH",
    "MAX_CONFIDENCE_INTERVAL_WIDTH",
    "MIN_VALUE_WITHIN_THE_HORIZON",
    "MAX_VALUE_WITHIN_THE_HORIZON",
    "DISTANCE_TO_THRESHOLD_VALUE",
];

/// The relations to a threshold, with the operators of a `range` query.
const RELATIONS: [(&str, &str); 4] = [
    ("GREATER_THAN", "gt"),
    ("GREATER_THAN_OR_EQUAL_TO", "gte"),
    ("LESS_THAN", "lt"),
    ("LESS_THAN_OR_EQUAL_TO", "lte"),
];

/// The filter and the metric of the ready-made `query`.
fn ready_made(fields: &Fields, query: &str) -> Result<(Option<Value>, Metric), Refusal> {
    let metric = |kind: &str, field: &str| {
        let aggregation = json!({kind: {"field": field}});
        (query.to_owned(), aggregation, kind == "min")
    };
    let kind = if query.starts_with("MIN") {
        "min"
    } else {
        "max"
    };
    if query.ends_with("WIDTH") {
        return Ok((None, metric(kind, "confidence_interval_width")));
    }
    if query.ends_with("HORIZON") {
        return Ok((None, metric(kind, "forecast_value")));
    }
    let threshold = fields.get("threshold");
    let relations = RELATIONS.map(|(name, _)| name);
    let relation = named(
        fields,
        ("relation_to_threshold", "transport.RelationalOperation"),
        &relations,
    )?;
    let (Some(threshold), Some(relation)) = (threshold, relation) else {
        let threshold = threshold.map_or_else(|| "null".to_owned(), ToString::to_string);
        return Err(invalid(&format!(
            "Must set threshold and relation_to_threshold, but get {threshold} and {}",
            relation.unwrap_or("null")
        )));
    };
    if !threshold.is_number() {
        return Err(Refusal::bad("[threshold] must be a number"));
    }
    let operator = RELATIONS.iter().find(|(name, _)| *name == relation);
    let operator = operator.map_or("gt", |(_, operator)| operator);
    let filter = json!({"range": {"forecast_value": {operator: threshold}}});
    let kind = if operator.starts_with('g') {
        "max"
    } else {
        "min"
    };
    Ok((Some(filter), metric(kind, "forecast_value")))
}

/// The metrics of the request's own `subaggregations`.
fn own(fields: &Fields) -> Result<Vec<Metric>, Refusal> {
    let list = fields.list("subaggregations")?.into_iter().flatten();
    let metrics = list.map(|entry| {
        let entry = Fields::of(entry, "subaggregations")?;
        let is_first = match entry.text("order")?.as_deref() {
            None | Some("ASC") => true,
            Some("DESC") => false,
            Some(other) => {
                return Err(Refusal::bad(format!(
                    "No enum constant org.opensearch.timeseries.model.Order.{other}"
                )));
            }
        };
        let query = entry.get("aggregation_query").and_then(Value::as_object);
        let (name, aggregation) = query
            .and_then(|query| query.iter().next())
            .ok_or_else(|| Refusal::bad("[aggregation_query] must have an aggregation"))?;
        Ok((name.clone(), aggregation.clone(), is_first))
    });
    metrics.collect()
}

impl TopForecasts {
    /// What is `wanted` of the forecaster with this id, whose last trial was `trial`.
    ///
    /// # Errors
    ///
    /// The forecaster does not have it.
    pub fn new(
        wanted: Wanted,
        (id, forecaster): (&str, &Definition),
        trial: Option<&str>,
    ) -> Result<Self, Refusal> {
        if !forecaster.is_parted() {
            return Err(Refusal::bad(format!(
                "No category fields found for forecaster ID {id}"
            )));
        }
        let all = &forecaster.categories;
        if let Some(field) = wanted.split_by.iter().find(|field| !all.contains(field)) {
            return Err(Refusal::bad(format!(
                "Category field {field} doesn't exist for forecaster ID {id}"
            )));
        }
        let task = match (wanted.run_once, wanted.task) {
            (false, _) => None,
            (true, Some(task)) => Some(task),
            (true, None) => {
                let missing = || Refusal {
                    kind: "resource_not_found_exception",
                    ..Refusal::status(
                        404,
                        format!("No latest run once tasks found for forecaster ID {id}"),
                    )
                };
                Some(trial.ok_or_else(missing)?.to_owned())
            }
        };
        if wanted.size > MOST {
            return Err(Refusal::bad(format!("Size cannot exceed {MOST}")));
        }
        if wanted.size <= 0 {
            return Err(Refusal::bad("Size must be a positive integer"));
        }
        let is_part = (1..all.len()).contains(&wanted.split_by.len());
        Ok(Self {
            forecaster: id.to_owned(),
            task,
            category: wanted.split_by.into_iter().next().filter(|_| is_part),
            filter: if wanted.at_the_end {
                Some(json!({"term": {"horizon_index": forecaster.horizon}}))
            } else {
                wanted.filter
            },
            metrics: wanted.metrics,
            size: wanted.size,
            range: (wanted.from, wanted.from + forecaster.interval.millis()),
        })
    }

    /// The search for the forecasts of each entity.
    #[must_use]
    pub fn search(&self) -> Value {
        let (start, end) = self.range;
        let mut filter = vec![
            json!({"range": {"data_end_time": {"gte": start, "lt": end}}}),
            json!({"exists": {"field": "forecast_value"}}),
            json!({"term": {"forecaster_id": self.forecaster}}),
        ];
        filter.extend(self.filter.clone());
        let mut bool = json!({});
        if let Some(task) = &self.task {
            filter.push(json!({"term": {"task_id": task}}));
        } else {
            bool["must_not"] = json!([{"exists": {"field": "task_id"}}]);
        }
        bool["filter"] = json!(filter);
        let order = self.metrics.iter().map(|(name, _, is_first)| {
            let order = if *is_first { "asc" } else { "desc" };
            json!({name: order})
        });
        let mut terms = json!({"size": self.size, "order": order.collect::<Value>()});
        if let Some(category) = &self.category {
            terms["script"] = json!({
                "lang": "painless", "source": CATEGORY, "params": {"categoryField": category}
            });
        } else {
            terms["field"] = json!("entity_id");
        }
        let metrics = self.metrics.iter();
        let mut metrics: Map<String, Value> = metrics
            .map(|(name, aggregation, _)| (name.clone(), aggregation.clone()))
            .collect();
        metrics.insert(
            ONE.into(),
            json!({"top_hits": {"size": 1, "_source": ["entity"]}}),
        );
        json!({
            "size": 0,
            "track_total_hits": false,
            "query": {"bool": bool},
            "aggregations": {BUCKETS: {"terms": terms, "aggregations": metrics}},
        })
    }

    /// The buckets that the API shows, of the `answer` to that search.
    ///
    /// # Errors
    ///
    /// 404 when there are none, and 500 when one has no number.
    pub fn buckets(&self, answer: &Value) -> Result<Vec<Value>, Refusal> {
        let Some(buckets) = answer["aggregations"][BUCKETS]["buckets"].as_array() else {
            return Ok(Vec::new());
        };
        if buckets.is_empty() {
            return Err(Refusal {
                kind: "resource_not_found_exception",
                ..Refusal::status(
                    404,
                    "No forecast value found. forecast_from timestamp or other parameters might be incorrect.",
                )
            });
        }
        let shown = buckets.iter().enumerate().map(|(at, bucket)| {
            let key = if let Some(category) = &self.category {
                json!({category: bucket["key"]})
            } else {
                let entity = &bucket[ONE]["hits"]["hits"][0]["_source"]["entity"];
                let parts = entity.as_array().into_iter().flatten();
                let parts = parts.filter_map(|part| {
                    Some((part["name"].as_str()?.to_owned(), part["value"].clone()))
                });
                Value::Object(parts.collect())
            };
            let mut shown =
                json!({"key": key, "doc_count": bucket["doc_count"], "bucket_index": at});
            for (name, ..) in &self.metrics {
                let value = bucket[name].get("value").ok_or_else(|| {
                    Refusal::status(500, "Failed to find valid aggregation result")
                })?;
                shown[name] = value.clone();
            }
            Ok(shown)
        });
        shown.collect()
    }
}

/// What the body of a request says, before it is held against a forecaster.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    split_by: Vec<String>,
    run_once: bool,
    task: Option<String>,
    from: i64,
    size: i64,
    filter: Option<Value>,
    /// Whether only the forecasts of the last row ahead count.
    at_the_end: bool,
    metrics: Vec<Metric>,
}

impl Wanted {
    /// What `body` says.
    ///
    /// # Errors
    ///
    /// Something is missing, or cannot be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        const BUILD_IN: &str = "BUILD_IN_QUERY";
        let fields = Fields::of(body, "body")?;
        let kinds = [BUILD_IN, "CUSTOM_QUERY"];
        let kind = named(&fields, ("filter_by", "model.FilterBy"), &kinds)?;
        let query = named(
            &fields,
            ("build_in_query", "transport.BuildInQuery"),
            &QUERIES,
        )?;
        let kind = kind.ok_or_else(|| invalid("Must set filter_by"))?;
        let from = fields.whole("forecast_from")?;
        let from =
            from.ok_or_else(|| invalid("Must set forecast_from with epoch of milliseconds"))?;
        let (filter, metrics) = match (kind == BUILD_IN, query) {
            (true, Some(query)) => {
                let (filter, metric) = ready_made(&fields, query)?;
                (filter, vec![metric])
            }
            (false, None) => {
                let metrics = own(&fields)?;
                if metrics.is_empty() {
                    return Err(invalid("Must set subaggregations"));
                }
                (fields.get("filter_query").cloned(), metrics)
            }
            _ => {
                return Err(Refusal::bad(
                    "If 'filter_by' is set to BUILD_IN_QUERY, a 'build_in_query' type must be provided. Otherwise, \
                     'build_in_query' should not be given.",
                ));
            }
        };
        let run_once = fields.flag("run_once")? == Some(true);
        let task = fields.text("task_id")?.filter(|task| !task.is_empty());
        if !run_once && task.is_some() {
            return Err(invalid("task id must not be set when run_once is false"));
        }
        let split_by = fields.text("split_by")?.unwrap_or_default();
        let split_by = split_by.split(',').filter(|field| !field.is_empty());
        Ok(Self {
            split_by: split_by.map(str::to_owned).collect(),
            run_once,
            task,
            from,
            size: fields.whole("size")?.unwrap_or(SIZE),
            filter,
            at_the_end: query.is_some_and(|query| query.ends_with("WIDTH")),
            metrics,
        })
    }
}

#[cfg(test)]
mod tests;
