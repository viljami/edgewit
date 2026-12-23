//! The condition of a bucket-level trigger: a script over each bucket of an aggregation, which picks the buckets that
//! get an alert.

use edgewit_core::aggs::script::{Script, Val};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, needed, object, script},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// The names of the script's params, with where their values are in a bucket.
    paths: Vec<(String, String)>,
    /// The aggregation whose buckets are looked at.
    pub parent: String,
    script: Script,
    /// Whether a value that is not there is 0; without it, such a bucket is left out.
    zeros: bool,
}

/// A bucket that the condition picked.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    pub keys: Vec<String>,
    pub bucket: Value,
    /// Its position in the aggregation.
    pub index: usize,
}

impl Bucket {
    /// What tells this bucket's alert from the others.
    #[must_use]
    pub fn id(&self) -> String {
        self.keys.join("#")
    }

    /// The part of an alert that describes the bucket.
    #[must_use]
    pub fn content(&self, parent: &str) -> Value {
        json!({
            "parent_bucket_path": parent,
            "bucket_keys": self.keys,
            "bucket": self.bucket,
        })
    }
}

impl Selector {
    /// The `condition` of the trigger `name`.
    ///
    /// # Errors
    ///
    /// A field is missing, or the script is outside what Edgewit runs.
    pub fn parse(condition: &Fields, name: &str) -> Result<Self, Refusal> {
        let missing = |field: &str| {
            Refusal::bad(format!(
                "Missing required field [{field}] for bucket_selector aggregation [{name}]"
            ))
        };
        if condition.contains_key("composite_agg_filter") {
            return Err(Refusal::bad(
                "[composite_agg_filter] is not supported by Edgewit: filter in the monitor's query",
            ));
        }
        let paths = condition
            .get("buckets_path")
            .ok_or_else(|| missing("buckets_path"))?;
        let paths = object(paths, "buckets_path")?.iter().map(|(name, path)| {
            let path = path.as_str().ok_or_else(|| {
                Refusal::bad(format!("[{name}] of [buckets_path] must be a text"))
            })?;
            Ok((name.clone(), path.to_owned()))
        });
        let source = script(condition, "script", "painless")?.ok_or_else(|| missing("script"))?;
        Ok(Self {
            paths: paths.collect::<Result<_, Refusal>>()?,
            parent: needed(condition, "parent_bucket_path")
                .map_err(|_| missing("parent_bucket_path"))?,
            script: Script::painless(&source).ok_or_else(|| {
                Refusal::bad(format!(
                    "The script [{source}] of the trigger [{name}] is not supported by Edgewit: it may use params, \
                     numbers, arithmetic, comparisons, && || ! ?:, if, return and Math functions"
                ))
            })?,
            zeros: match condition.get("gap_policy").and_then(Value::as_str) {
                None | Some("skip") => false,
                Some("insert_zeros") => true,
                Some(policy) => {
                    return Err(Refusal::bad(format!("Invalid gap policy: [{policy}]")));
                }
            },
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let paths: Map<String, Value> = self
            .paths
            .iter()
            .map(|(name, path)| (name.clone(), json!(path)))
            .collect();
        json!({
            "buckets_path": paths,
            "parent_bucket_path": self.parent,
            "script": {"source": self.script.source, "lang": "painless"},
            "gap_policy": if self.zeros { "insert_zeros" } else { "skip" },
        })
    }

    /// The buckets of `answer`, a search's, that the condition holds for.
    ///
    /// # Errors
    ///
    /// Why it cannot tell: the aggregation is not there, or the script stopped.
    pub fn pick(&self, answer: &Value) -> Result<Vec<Bucket>, String> {
        let parent = self
            .parent
            .split('>')
            .try_fold(&answer["aggregations"], |at, name| at.get(name.trim()));
        let buckets = match parent.map(|parent| &parent["buckets"]) {
            Some(Value::Array(buckets)) => buckets.iter().map(|bucket| (None, bucket)).collect(),
            Some(Value::Object(buckets)) => buckets
                .iter()
                .map(|(name, bucket)| (Some(name.as_str()), bucket))
                .collect::<Vec<_>>(),
            _ => return Err(format!("[{}] has no buckets", self.parent)),
        };
        let mut picked = Vec::new();
        for (index, (name, bucket)) in buckets.into_iter().enumerate() {
            if self.holds(bucket)? {
                picked.push(Bucket {
                    keys: keys(name, bucket),
                    bucket: bucket.clone(),
                    index,
                });
            }
        }
        Ok(picked)
    }

    fn holds(&self, bucket: &Value) -> Result<bool, String> {
        let mut vars = Vec::new();
        for (name, path) in &self.paths {
            let value = match number(bucket, path)? {
                Some(value) => value,
                None if self.zeros => 0.0,
                None => return Ok(false),
            };
            vars.push((name.clone(), Val::Num(value)));
        }
        match self.script.run(vars, &[]) {
            Ok(Val::Bool(holds)) => Ok(holds),
            Ok(_) => Err(format!(
                "the script [{}] is no yes or no",
                self.script.source
            )),
            Err(failure) => Err(format!(
                "the script [{}] failed: {}",
                self.script.source,
                failure.cause().1
            )),
        }
    }
}

/// The key of a bucket as texts: one for each source of a composite aggregation.
fn keys(name: Option<&str>, bucket: &Value) -> Vec<String> {
    let text = |value: &Value| {
        let text = value.as_str().map(str::to_owned);
        text.unwrap_or_else(|| value.to_string())
    };
    match (name, &bucket["key"]) {
        (Some(name), _) => vec![name.to_owned()],
        (None, Value::Object(keys)) => keys.values().map(text).collect(),
        (None, key) => vec![text(key)],
    }
}

/// The number at `path` in `bucket`: `_count`, `metric`, `metric.stat`, `percentiles[50.0]` or `agg>metric`.
fn number(bucket: &Value, path: &str) -> Result<Option<f64>, String> {
    let mut at = bucket;
    let mut names = path.split('>').map(str::trim).peekable();
    while let Some(name) = names.next() {
        if names.peek().is_none() {
            let found = last(at, name).filter(|found| found.is_null() || found.is_number());
            let found = found.ok_or_else(|| format!("[{path}] leads to no number in a bucket"))?;
            return Ok(found.as_f64());
        }
        at = at
            .get(name)
            .ok_or_else(|| format!("[{path}] leads to nothing in a bucket"))?;
    }
    Ok(None)
}

/// The value that `name` is in `at`; null when the aggregation has none.
fn last<'a>(at: &'a Value, name: &str) -> Option<&'a Value> {
    match name {
        "_count" => return at.get("doc_count"),
        "_key" => return at.get("key"),
        _ => {}
    }
    if let Some(metric) = at.get(name) {
        return metric.get("value");
    }
    let (metric, stat) = name
        .strip_suffix(']')
        .and_then(|name| name.split_once('['))
        .or_else(|| name.rsplit_once('.'))?;
    let metric = at.get(metric)?;
    metric.get(stat).or_else(|| metric.get("values")?.get(stat))
}

#[cfg(test)]
mod tests;
