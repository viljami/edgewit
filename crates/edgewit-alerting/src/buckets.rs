//! The condition of a bucket-level trigger: a script over each bucket of an aggregation, which picks the buckets that
//! get an alert.

mod filter;
mod path;

use std::time::{Duration, Instant};

use edgewit_core::{
    aggs::number_script::{NumberScript, Var},
    painless::{Definition, For, PAINLESS},
};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::{Fields, script},
    run::Scripts,
};
use filter::Filter;

/// How long the script of a trigger may take for all buckets together. The last one may still take the time that one may.
const LONGEST: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// The names of the script's params, with where their values are in a bucket.
    paths: Vec<(String, String)>,
    /// The aggregation whose buckets are looked at.
    pub parent: String,
    script: Definition,
    /// Whether a value that is not there is 0 instead of `NaN`.
    zeros: bool,
    /// Which buckets the script is asked about.
    filter: Option<Filter>,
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
    /// A field is missing, unknown or something else.
    pub fn parse(condition: &Fields, name: &str) -> Result<Self, Refusal> {
        let missing = |field: &str| {
            Refusal::parsing(format!(
                "Missing required field [{field}] for bucket_selector aggregation [{name}]"
            ))
        };
        let (mut paths, mut parent, mut filter) = (None, None, None);
        let mut zeros = false;
        for (field, value) in condition {
            match (field.as_str(), value) {
                (_, Value::Null | Value::Bool(_) | Value::Number(_)) => {
                    let token = token(value);
                    let why = format!("Unexpected token {token} in [{name}].");
                    return Err(Refusal::parsing(why));
                }
                ("script", Value::String(_) | Value::Object(_)) => {}
                ("buckets_path", value) => paths = Some(read_paths(value)?),
                ("parent_bucket_path", Value::String(path)) => parent = Some(path.clone()),
                ("gap_policy", Value::String(policy)) => {
                    zeros = match policy.as_str() {
                        "skip" => false,
                        "insert_zeros" => true,
                        _ => {
                            return Err(Refusal::parsing(format!(
                                "Invalid gap policy: [{policy}], accepted values: [insert_zeros, skip]"
                            )));
                        }
                    }
                }
                ("filter", Value::Object(one)) => {
                    filter = Some(Filter::One(filter::read(one, name)?));
                }
                ("composite_agg_filter", Value::Object(sources)) => {
                    let sources = sources.iter().map(|(source, one)| {
                        let one = one.as_object().ok_or_else(filter::empty)?;
                        Ok((source.clone(), filter::read(one, name)?))
                    });
                    filter = Some(Filter::Sources(sources.collect::<Result<_, Refusal>>()?));
                }
                _ => {
                    let token = token(value);
                    return Err(Refusal::parsing(format!(
                        "Unknown key for a {token} in [{name}]: [{field}]."
                    )));
                }
            }
        }
        Ok(Self {
            paths: paths.ok_or_else(|| missing("buckets_path"))?,
            script: script(condition, "script", PAINLESS)?.ok_or_else(|| missing("script"))?,
            parent: parent.ok_or_else(|| missing("parent_bucket_path"))?,
            zeros,
            filter,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let paths: Map<String, Value> = self
            .paths
            .iter()
            .map(|(name, path)| (name.clone(), json!(path)))
            .collect();
        let mut shown = json!({
            "buckets_path": paths,
            "parent_bucket_path": self.parent,
            "script": self.script.render(),
            "gap_policy": if self.zeros { "insert_zeros" } else { "skip" },
        });
        if let Some(filter) = &self.filter {
            let (name, filter) = filter.render();
            shown[name] = filter;
        }
        shown
    }

    /// The buckets of `answer`, a search's, that the condition holds for.
    ///
    /// # Errors
    ///
    /// Why it cannot tell: the aggregation is not there, or the script stopped.
    pub fn pick(&self, answer: &Value, scripts: &Scripts) -> Result<Vec<Bucket>, String> {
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
        let script = NumberScript::on(&self.script, For::BucketSelector, &scripts.stored);
        let script = script.map_err(scripts.tell)?;
        let started = Instant::now();
        let mut picked = Vec::new();
        for (index, (name, bucket)) in buckets.into_iter().enumerate() {
            let is_asked = match &self.filter {
                Some(filter) => filter.takes(name, bucket)?,
                None => true,
            };
            if !is_asked {
                continue;
            }
            if started.elapsed() > LONGEST {
                let seconds = LONGEST.as_secs();
                return Err(format!("the script ran for more than {seconds}s"));
            }
            if script.keeps(&self.vars(bucket)?).map_err(scripts.tell)? {
                picked.push(Bucket {
                    keys: keys(name, bucket),
                    bucket: bucket.clone(),
                    index,
                });
            }
        }
        Ok(picked)
    }

    /// The numbers of `bucket` that the script asks for.
    fn vars(&self, bucket: &Value) -> Result<Vec<Var>, String> {
        let vars = self.paths.iter().map(|(name, path)| {
            let value = path::number(bucket, path, self.zeros)?;
            Ok((name.clone(), value))
        });
        vars.collect()
    }
}

/// The names of params, with the paths to their values: one path is `_value`, those of a list `_value0`, `_value1` and so on.
fn read_paths(value: &Value) -> Result<Vec<(String, String)>, Refusal> {
    let text = |value: &Value| match value {
        Value::String(text) => Ok(text.clone()),
        Value::Null => Err(Refusal::bad("A path of [buckets_path] must not be null")),
        value => Ok(value.to_string()),
    };
    match value {
        Value::Array(paths) => {
            let paths = paths.iter().enumerate();
            paths
                .map(|(at, path)| Ok((format!("_value{at}"), text(path)?)))
                .collect()
        }
        Value::Object(paths) => {
            let paths = paths.iter();
            paths
                .map(|(name, path)| Ok((name.clone(), text(path)?)))
                .collect()
        }
        path => Ok(vec![("_value".to_owned(), text(path)?)]),
    }
}

/// What the plugin calls the start of `value`.
fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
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
        (None, Value::Array(_)) if bucket["key_as_string"].is_string() => {
            vec![text(&bucket["key_as_string"])]
        }
        (None, key) => vec![text(key)],
    }
}

#[cfg(test)]
mod tests;
