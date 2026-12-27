//! How far a document-level monitor has looked through its indices: the highest sequence number of each shard. Kept and
//! shown as OpenSearch keeps it, with the UUID of each index beside it.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

/// The index that the positions are in, as in OpenSearch. The monitors are not in it.
pub const INDEX: &str = ".opendistro-alerting-config";

/// Before the first document of a shard.
pub const BEGINNING: i64 = -1;

/// An index as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub uuid: String,
    /// When it was made, in milliseconds since 1970.
    pub created: i64,
    pub shards: usize,
}

/// The positions of one monitor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Positions {
    /// When they were last set.
    at: i64,
    indices: BTreeMap<String, Position>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Position {
    uuid: String,
    shards: Vec<i64>,
}

/// Where a run starts in an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// Behind these numbers of its shards.
    After(Vec<i64>),
    /// Behind what it has now: it was there before the monitor looked at it.
    Now,
}

impl Positions {
    /// Those of a monitor that looks at nothing from before `at`.
    #[must_use]
    pub fn new(at: i64) -> Self {
        Self {
            at,
            indices: BTreeMap::new(),
        }
    }

    /// Whether the monitor has looked at `index`, or at one of its name before.
    #[must_use]
    pub fn knows(&self, index: &Index) -> bool {
        self.indices.contains_key(&index.name)
    }

    /// Where the monitor goes on in `index`. An index that was made since the last run, such as the next one of a data
    /// stream or one that was deleted and made again, starts with its first document.
    #[must_use]
    pub fn start(&self, index: &Index) -> Start {
        let known = self.indices.get(&index.name);
        match known.filter(|known| known.uuid == index.uuid && known.shards.len() == index.shards) {
            Some(known) => Start::After(known.shards.clone()),
            None if known.is_some() || index.created > self.at => {
                Start::After(vec![BEGINNING; index.shards])
            }
            None => Start::Now,
        }
    }

    /// Sets how far the monitor has looked through `index`.
    pub fn set(&mut self, index: &Index, shards: Vec<i64>) {
        let position = Position {
            uuid: index.uuid.clone(),
            shards,
        };
        self.indices.insert(index.name.clone(), position);
    }

    /// Notes that they are those of `at`, and forgets the indices that are not `there`.
    pub fn finish(&mut self, at: i64, there: &[Index]) {
        self.at = at;
        self.indices
            .retain(|name, _| there.iter().any(|index| index.name == *name));
    }

    /// The id of their document.
    #[must_use]
    pub fn id(monitor: &str) -> String {
        format!("{monitor}-metadata")
    }

    #[must_use]
    pub fn render(&self, monitor: &str) -> Value {
        let indices = self.indices.iter().map(|(name, position)| {
            let mut shown = Map::new();
            for (shard, last) in position.shards.iter().enumerate() {
                shown.insert(shard.to_string(), json!(last));
            }
            shown.insert("index".into(), json!(name));
            shown.insert("shards_count".into(), json!(position.shards.len()));
            shown.insert("uuid".into(), json!(position.uuid));
            (name.clone(), Value::Object(shown))
        });
        json!({"metadata": {
            "monitor_id": monitor,
            "last_run_context": indices.collect::<Map<_, _>>(),
            "last_run_time": self.at,
        }})
    }

    /// The positions that [`Self::render`] wrote.
    #[must_use]
    pub fn read(document: &Value) -> Self {
        let metadata = &document["metadata"];
        let indices = metadata["last_run_context"].as_object();
        let position = |shown: &Value| Position {
            uuid: shown["uuid"].as_str().unwrap_or_default().to_owned(),
            shards: (0_usize..)
                .map_while(|shard| shown[shard.to_string()].as_i64())
                .collect(),
        };
        Self {
            at: metadata["last_run_time"].as_i64().unwrap_or(0),
            indices: indices
                .into_iter()
                .flatten()
                .map(|(name, shown)| (name.clone(), position(shown)))
                .collect(),
        }
    }
}

/// The settings and mappings of [`INDEX`].
#[must_use]
pub fn index() -> Value {
    json!({
        "settings": {"index": {"hidden": true, "number_of_shards": 1, "auto_expand_replicas": "0-1"}},
        "mappings": {"dynamic": false, "properties": {}},
    })
}

#[cfg(test)]
mod tests;
