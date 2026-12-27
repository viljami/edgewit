//! What a transform is: the `transform` of a request, with the plugin's words for what it refuses.

use serde_json::{Map, Value, json};

use crate::{Refusal, group::Group, schedule::Schedule};

/// What OpenSearch 3.10.1 shows as `schema_version`.
const SCHEMA_VERSION: u64 = 31;

/// The most buckets of a page, and of one that is continuous.
const PAGE_SIZE: i64 = 10_000;
const PAGE_SIZE_CONTINUOUS: i64 = 1000;

/// The aggregations that a transform may have.
const AGGREGATIONS: [&str; 6] = ["sum", "max", "min", "value_count", "avg", "percentiles"];

/// The fields that OpenSearch fills in, or no longer reads. They may be in a request, which often is an answer changed.
const IGNORED: [&str; 7] = [
    "transform_id",
    "schema_version",
    "updated_at",
    "enabled_at",
    "metadata_id",
    "roles",
    "user",
];

#[derive(Debug, Clone)]
pub struct Definition {
    pub enabled: bool,
    pub continuous: bool,
    pub schedule: Schedule,
    pub description: String,
    pub source_index: String,
    pub target_index: String,
    /// The query that chooses the documents.
    pub query: Value,
    pub page_size: u32,
    pub groups: Vec<Group>,
    pub aggregations: Map<String, Value>,
}

impl Definition {
    /// The transform in `body`, written at `now`.
    ///
    /// # Errors
    ///
    /// Something is missing, unknown, or not supported.
    pub fn parse(body: &Value, now: i64) -> Result<Self, Refusal> {
        let empty = Map::new();
        let transform = body.get("transform").and_then(Value::as_object);
        let fields = transform.unwrap_or(&empty);
        let mut read = Fields {
            fields,
            known: IGNORED.to_vec(),
        };
        let definition = Self {
            enabled: read.flag("enabled")?.unwrap_or(true),
            continuous: read.flag("continuous")?.unwrap_or(false),
            query: read.value("data_selection_query").map_or_else(
                || json!({"match_all": {"boost": 1.0}}),
                |query| match query["match_all"].as_object() {
                    Some(plain) if plain.is_empty() => json!({"match_all": {"boost": 1.0}}),
                    _ => query.clone(),
                },
            ),
            groups: groups(read.value("groups"))?,
            aggregations: aggregations(read.value("aggregations"))?,
            schedule: Schedule::parse(read.needed("schedule", "schedule")?, now)?,
            description: read.text("description", "description")?,
            source_index: read.text("source_index", "source index")?,
            target_index: read.text("target_index", "target index")?,
            page_size: page_size(read.needed("page_size", "page size")?, fields)?,
        };
        if let Some(other) = fields
            .keys()
            .find(|key| !read.known.contains(&key.as_str()))
        {
            return Err(Refusal::bad(format!(
                "Invalid field [{other}] found in Transforms."
            )));
        }
        if definition.groups.is_empty() {
            return Err(Refusal::bad("Groupings are Empty"));
        }
        if definition.source_index == definition.target_index {
            return Err(Refusal::bad("Source and target indices cannot be the same"));
        }
        Ok(definition)
    }

    /// The transform `id` as the API shows it. `updated_at` and `enabled_at` are in milliseconds since 1970.
    #[must_use]
    pub fn render(&self, id: &str, metadata_id: Option<&str>, times: (i64, Option<i64>)) -> Value {
        let groups: Vec<Value> = self.groups.iter().map(Group::render).collect();
        json!({
            "transform_id": id,
            "schema_version": SCHEMA_VERSION,
            "schedule": self.schedule.render(),
            "metadata_id": metadata_id,
            "updated_at": times.0,
            "enabled": self.enabled,
            "enabled_at": times.1.filter(|_| self.enabled),
            "description": self.description,
            "source_index": self.source_index,
            "data_selection_query": self.query,
            "target_index": self.target_index,
            "page_size": self.page_size,
            "groups": groups,
            "aggregations": self.aggregations,
            "continuous": self.continuous,
        })
    }

    /// Refuses a `new` definition that changes what the documents written so far depend on.
    ///
    /// # Errors
    ///
    /// A 400 that names the fields.
    pub fn check_update(&self, new: &Self) -> Result<(), Refusal> {
        let (old, new) = (
            self.render("", None, (0, None)),
            new.render("", None, (0, None)),
        );
        let fixed = [
            "source_index",
            "target_index",
            "data_selection_query",
            "groups",
            "aggregations",
            "continuous",
        ];
        let changed: Vec<&str> = fixed
            .into_iter()
            .filter(|name| old[*name] != new[*name])
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        Err(Refusal::status(
            400,
            format!("Not allowed to modify [{}]", changed.join(", ")),
        ))
    }
}

/// The fields of a request, which notes those that are read.
struct Fields<'a> {
    fields: &'a Map<String, Value>,
    known: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    fn value(&mut self, name: &'static str) -> Option<&'a Value> {
        self.known.push(name);
        self.fields.get(name).filter(|value| !value.is_null())
    }

    fn needed(&mut self, name: &'static str, called: &str) -> Result<&'a Value, Refusal> {
        self.value(name)
            .ok_or_else(|| Refusal::bad(format!("Transform {called} is null")))
    }

    fn text(&mut self, name: &'static str, called: &str) -> Result<String, Refusal> {
        let value = self.needed(name, called)?;
        Ok(value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned))
    }

    fn flag(&mut self, name: &'static str) -> Result<Option<bool>, Refusal> {
        self.value(name)
            .map(|value| match (value, value.as_str()) {
                (Value::Bool(flag), _) => Ok(*flag),
                (_, Some("true")) => Ok(true),
                (_, Some("false")) => Ok(false),
                (_, text) => Err(Refusal::bad(format!(
                    "Failed to parse value [{}] as only [true] or [false] are allowed.",
                    text.map_or_else(|| value.to_string(), str::to_owned)
                ))),
            })
            .transpose()
    }
}

fn page_size(value: &Value, fields: &Map<String, Value>) -> Result<u32, Refusal> {
    let is_continuous = fields.get("continuous") == Some(&Value::Bool(true));
    let (most, text) = if is_continuous {
        (PAGE_SIZE_CONTINUOUS, "1,000")
    } else {
        (PAGE_SIZE, "10,000")
    };
    let number = value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
    number
        .filter(|size| (1..=most).contains(size))
        .and_then(|size| u32::try_from(size).ok())
        .ok_or_else(|| Refusal::bad(format!("Page size must be between 1 and {text}")))
}

fn groups(value: Option<&Value>) -> Result<Vec<Group>, Refusal> {
    let entries = value.and_then(Value::as_array);
    let groups: Vec<Group> = entries
        .into_iter()
        .flatten()
        .map(Group::parse)
        .collect::<Result<_, _>>()?;
    for (at, group) in groups.iter().enumerate() {
        // OpenSearch never answers this one.
        if groups[..at].iter().any(|one| one.target == group.target) {
            return Err(Refusal::bad(format!(
                "Two groups have the target field [{}]",
                group.target
            )));
        }
    }
    Ok(groups)
}

fn aggregations(value: Option<&Value>) -> Result<Map<String, Value>, Refusal> {
    let aggregations = value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for aggregation in aggregations.values() {
        let kinds = aggregation.as_object().into_iter().flat_map(Map::keys);
        for kind in kinds.filter(|key| !["meta", "aggs", "aggregations"].contains(&key.as_str())) {
            if kind == "scripted_metric" {
                return Err(Refusal::bad(
                    "Edgewit does not support the aggregation [scripted_metric]",
                ));
            }
            if !AGGREGATIONS.contains(&kind.as_str()) {
                return Err(Refusal::bad(format!("Unsupported aggregation [{kind}]")));
            }
        }
    }
    Ok(aggregations)
}

#[cfg(test)]
mod tests;
