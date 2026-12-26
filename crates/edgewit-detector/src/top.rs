//! Which entities had the worst anomalies, or the most.

use serde_json::{Map, Value, json};

use crate::{Refusal, definition::Definition, fields::Fields};

/// How many entities are shown, usually and at most.
const SIZE: i64 = 10;
const MOST: i64 = 10_000;

/// Which are wanted.
#[derive(Debug, Clone, PartialEq)]
pub struct Top {
    detector: String,
    /// The task whose results count; `None` for the results of documents that came in.
    task: Option<String>,
    /// The fields to part the results by, some of those of the detector.
    categories: Vec<String>,
    by_count: bool,
    size: usize,
    range: (i64, i64),
}

/// The results that a search is about.
#[derive(Debug, Clone, Copy)]
pub enum Which<'a> {
    /// Those of documents that came in.
    New,
    /// Those of old documents, with the task of the last look at them, if there was one.
    Old(Option<&'a str>),
}

impl Top {
    /// What `body` wants of the detector with this id.
    ///
    /// # Errors
    ///
    /// Something is missing, or cannot be.
    pub fn parse(
        body: &Value,
        (id, detector): (&str, &Definition),
        which: Which<'_>,
    ) -> Result<Self, Refusal> {
        let fields = Fields::of(body, "body")?;
        let time = |name: &str| fields.whole(name);
        let (Some(start), Some(end)) = (time("start_time_ms")?, time("end_time_ms")?) else {
            let reason = "Must set both start time and end time with epoch of milliseconds";
            return Err(Refusal::bad(reason));
        };
        if start >= end {
            return Err(Refusal::bad("Start time should be before end time"));
        }
        if !detector.is_parted() {
            return Err(Refusal::bad(format!(
                "No category fields found for detector ID {id}"
            )));
        }
        let categories = fields.texts("category_field")?.unwrap_or_default();
        if let Some(field) = categories
            .iter()
            .find(|field| !detector.categories.contains(field))
        {
            let reason = format!("Category field {field} doesn't exist for detector ID {id}");
            return Err(Refusal::bad(reason));
        }
        let task = match (which, fields.text("task_id")?) {
            (Which::New, _) => None,
            (Which::Old(None), _) => {
                let reason = format!("No historical tasks found for detector ID {id}");
                return Err(Refusal {
                    kind: "resource_not_found_exception",
                    ..Refusal::status(404, reason)
                });
            }
            (Which::Old(Some(last)), named) => Some(named.unwrap_or_else(|| last.to_owned())),
        };
        let by_count = match fields.text("order")?.as_deref() {
            None | Some("" | "severity") => false,
            Some("occurrence") => true,
            Some(order) => {
                return Err(Refusal::bad(format!(
                    "Ordering by {order} is not a valid option"
                )));
            }
        };
        let size = fields.whole("size")?.unwrap_or(SIZE);
        if size > MOST {
            return Err(Refusal::bad(format!("Size cannot exceed {MOST}")));
        }
        if size <= 0 {
            return Err(Refusal::bad("Size must be a positive integer"));
        }
        Ok(Self {
            detector: id.to_owned(),
            task,
            categories: if categories.is_empty() {
                detector.categories.clone()
            } else {
                categories
            },
            by_count,
            size: usize::try_from(size).unwrap_or_default(),
            range: (start, end),
        })
    }

    /// The search that counts the anomalies of each model.
    #[must_use]
    pub fn search(&self) -> Value {
        let (start, end) = self.range;
        let mut filter = vec![
            json!({"term": {"detector_id": self.detector}}),
            json!({"range": {"data_end_time": {"gte": start, "lt": end}}}),
            json!({"range": {"anomaly_grade": {"gt": 0}}}),
        ];
        let mut bool = json!({});
        if let Some(task) = &self.task {
            filter.push(json!({"term": {"task_id": task}}));
        } else {
            bool["must_not"] = json!([{"exists": {"field": "task_id"}}]);
        }
        bool["filter"] = json!(filter);
        json!({
            "size": 0,
            "query": {"bool": bool},
            "aggregations": {"models": {
                "terms": {"field": "model_id", "size": MOST},
                "aggregations": {
                    "worst": {"max": {"field": "anomaly_grade"}},
                    "one": {"top_hits": {"size": 1, "_source": ["entity"]}},
                }
            }}
        })
    }

    /// The buckets that the API shows, of the `answer` to that search.
    #[must_use]
    pub fn buckets(&self, answer: &Value) -> Vec<Value> {
        let models = answer["aggregations"]["models"]["buckets"].as_array();
        let mut found: Vec<(Map<String, Value>, u64, f64)> = Vec::new();
        for model in models.into_iter().flatten() {
            let entity = &model["one"]["hits"]["hits"][0]["_source"]["entity"];
            let entity = entity.as_array().into_iter().flatten();
            let named = entity.filter_map(|part| Some((part["name"].as_str()?, &part["value"])));
            let wanted =
                named.filter(|(name, _)| self.categories.iter().any(|field| field == name));
            let key: Map<String, Value> = wanted
                .map(|(name, value)| (name.to_owned(), value.clone()))
                .collect();
            let count = model["doc_count"].as_u64().unwrap_or_default();
            let worst = model["worst"]["value"].as_f64().unwrap_or_default();
            match found.iter_mut().find(|(other, ..)| *other == key) {
                Some((_, all, most)) => {
                    *all += count;
                    *most = most.max(worst);
                }
                None => found.push((key, count, worst)),
            }
        }
        found.sort_by(|(_, count, worst), (_, others, other)| {
            let by_count = count.cmp(others);
            let by_grade = worst.total_cmp(other);
            let order = if self.by_count {
                by_count.then(by_grade)
            } else {
                by_grade.then(by_count)
            };
            order.reverse()
        });
        found.truncate(self.size);
        let shown = found.into_iter();
        shown
            .map(|(key, count, worst)| json!({"key": key, "doc_count": count, "max_anomaly_grade": worst}))
            .collect()
    }
}

#[cfg(test)]
mod tests;
