//! The indices of the datasources, with the names of OpenSearch's plugin: one has the datasources, and each database has
//! one of its own.

use super::database::{Datasource, Place};
use axum::{Router, http::Method};
use edgewit_core::id;
use serde_json::{Value, json};

use crate::{
    internal::{self, Failed, send},
    node::Node,
    sm_jobs::encode,
};

/// The index with the datasources.
pub(super) const INDEX: &str = ".scheduler-geospatial-ip2geo-datasource";

/// What the names of the indices with databases begin with.
const DATA: &str = ".geospatial-ip2geo-data";

/// The most datasources that are read.
const MOST: usize = 10_000;

/// A datasource, and the change that it is from.
#[derive(Debug, Clone)]
pub(super) struct Kept {
    pub source: Datasource,
    seq_no: u64,
    primary_term: u64,
}

impl Kept {
    /// The datasource that `hit` has; `None` for one that is not there or cannot be read.
    fn of(mut hit: Value) -> Option<Self> {
        Some(Self {
            seq_no: hit["_seq_no"].as_u64()?,
            primary_term: hit["_primary_term"].as_u64()?,
            source: serde_json::from_value(hit["_source"].take()).ok()?,
        })
    }
}

fn all(hits: Value) -> Vec<Kept> {
    let Value::Array(hits) = hits else {
        return Vec::new();
    };
    hits.into_iter().filter_map(Kept::of).collect()
}

/// The indices, through the API of the whole cluster.
#[derive(Clone)]
pub(super) struct Sources(Router);

impl Sources {
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn of(node: &Node) -> Result<Self, Failed> {
        node.api.get().map(Self)
    }

    async fn ask(&self, method: Method, path: &str, body: &Value) -> Result<Value, Failed> {
        send(self.0.clone(), method, path, Some(body)).await
    }

    /// Every datasource.
    pub async fn all(&self) -> Result<Vec<Kept>, Failed> {
        let path = format!("/{INDEX}/_search?ignore_unavailable=true");
        let search = json!({"size": MOST, "seq_no_primary_term": true, "sort": "_doc"});
        let mut found = self.ask(Method::POST, &path, &search).await?;
        Ok(all(found["hits"]["hits"].take()))
    }

    /// Those of the datasources `names` that are there.
    pub async fn named(&self, names: &[&str]) -> Result<Vec<Kept>, Failed> {
        let path = format!("/{INDEX}/_mget");
        let body = json!({"ids": names});
        let mut found = self.ask(Method::POST, &path, &body).await?;
        Ok(all(found["docs"].take()))
    }

    /// The datasource `name`.
    pub async fn one(&self, name: &str) -> Result<Option<Kept>, Failed> {
        Ok(self.named(&[name]).await?.pop())
    }

    /// Writes `source`, a new one: whether its name was free.
    pub async fn create(&self, source: &Datasource) -> Result<bool, Failed> {
        let mappings = json!({"dynamic": "false", "properties": {
            "name": {"type": "keyword"}, "state": {"type": "keyword"}, "endpoint": {"type": "keyword"},
        }});
        internal::create_index(&self.0, INDEX, json!({"index.hidden": true}), &mappings).await?;
        let path = format!("/{INDEX}/_create/{}?refresh=true", encode(&source.name));
        match self.ask(Method::PUT, &path, &json!(source)).await {
            Err(failed) if failed.status == 409 => Ok(false),
            written => written.map(|_| true),
        }
    }

    /// Writes `kept` in place of what it was.
    ///
    /// # Errors
    ///
    /// A 409 when somebody else changed or removed it since.
    pub async fn replace(&self, kept: &mut Kept) -> Result<(), Failed> {
        let path = format!(
            "/{INDEX}/_doc/{}?refresh=true&if_seq_no={}&if_primary_term={}",
            encode(&kept.source.name),
            kept.seq_no,
            kept.primary_term
        );
        let written = self.ask(Method::PUT, &path, &json!(kept.source)).await?;
        let number = |name: &str| written[name].as_u64().unwrap_or_default();
        (kept.seq_no, kept.primary_term) = (number("_seq_no"), number("_primary_term"));
        Ok(())
    }

    /// Removes the datasource `name`, and then its `indices`.
    pub async fn remove(&self, name: &str, indices: &[String]) -> Result<(), Failed> {
        let path = format!("/{INDEX}/_doc/{}?refresh=true", encode(name));
        send(self.0.clone(), Method::DELETE, &path, None).await?;
        self.drop_all(indices).await
    }

    /// Removes the `indices` with databases, those that are there.
    pub async fn drop_all(&self, indices: &[String]) -> Result<(), Failed> {
        for index in indices.iter().filter(|index| index.starts_with(DATA)) {
            let path = format!("/{}?ignore_unavailable=true", encode(index));
            send(self.0.clone(), Method::DELETE, &path, None).await?;
        }
        Ok(())
    }

    /// Makes the empty index `index` for a database.
    pub async fn begin(&self, index: &str) -> Result<(), Failed> {
        let settings = json!({"index.hidden": true, "index.refresh_interval": "-1"});
        let mappings = json!({"dynamic": "false", "properties": {
            "_cidr": {"type": "ip_range", "doc_values": false},
        }});
        internal::create_index(&self.0, &encode(index), settings, &mappings).await
    }

    /// Writes `places` into `index`.
    pub async fn write(&self, index: &str, places: Vec<Place>) -> Result<(), Failed> {
        let lines = places.into_iter().map(|Place { network, known }| {
            let action = json!({"index": {"_id": network}});
            format!("{action}\n{}\n", json!({"_cidr": network, "_data": known}))
        });
        let lines: String = lines.collect();
        let path = format!("/{}/_bulk?require_alias=false", encode(index));
        let answer = self.ask(Method::POST, &path, &lines.into()).await?;
        let mut items = answer["items"].as_array().into_iter().flatten();
        let error = items.find_map(|item| item["index"]["error"]["reason"].as_str());
        error.map_or(Ok(()), |error| {
            Err(Failed::without_answer(error.to_owned()))
        })
    }

    /// Makes `index` ready for searches, and lets nobody write to it any more.
    pub async fn end(&self, index: &str) -> Result<(), Failed> {
        let index = encode(index);
        for path in ["_refresh", "_forcemerge?max_num_segments=1"] {
            let path = format!("/{index}/{path}");
            send(self.0.clone(), Method::POST, &path, None).await?;
        }
        let settings = json!({"index.auto_expand_replicas": "0-all", "index.blocks.write": true});
        let path = format!("/{index}/_settings");
        self.ask(Method::PUT, &path, &settings).await.map(drop)
    }

    /// What `index` knows of each of `addresses`; `null` for one that is in none of its networks.
    ///
    /// # Errors
    ///
    /// A 404 when the index is gone.
    pub async fn places(&self, index: &str, addresses: &[String]) -> Result<Vec<Value>, Failed> {
        let lines = addresses.iter().map(|address| {
            let query = json!({"term": {"_cidr": address}});
            format!("{{}}\n{}\n", json!({"size": 1, "query": query}))
        });
        let lines: String = lines.collect();
        let path = format!("/{}/_msearch", encode(index));
        let mut answer = self.ask(Method::POST, &path, &lines.into()).await?;
        let Value::Array(answers) = answer["responses"].take() else {
            return Err(Failed::without_answer("the search has no answer"));
        };
        let places = answers.into_iter().map(|mut answer| {
            if let Some(reason) = answer["error"]["reason"].as_str() {
                let status = answer["status"].as_u64().unwrap_or(500);
                return Err(Failed {
                    status: u16::try_from(status).unwrap_or(500),
                    reason: reason.to_owned(),
                });
            }
            let known = answer.pointer_mut("/hits/hits/0/_source/_data");
            Ok(known.map(Value::take).unwrap_or_default())
        });
        places.collect()
    }
}

/// A name for a new index with a database of the datasource `name`.
pub(super) fn new_index(name: &str) -> Result<String, Failed> {
    let id = id::uuid().map_err(|err| Failed::without_answer(err.to_string()))?;
    Ok(format!("{DATA}.{name}.{id}"))
}
