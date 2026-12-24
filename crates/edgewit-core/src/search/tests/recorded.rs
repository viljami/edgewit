//! An index of short texts to ask queries of whose answers were recorded on OpenSearch.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    json_tree,
    search::{
        Filters,
        describe::describe,
        explain::explain,
        query::{self, Query},
        request, search,
    },
    shard::Change,
};

/// Texts, or documents, and what OpenSearch answered on an index of them.
#[derive(Deserialize)]
pub struct Recorded<T = String> {
    pub texts: Vec<T>,
    pub answers: Vec<Answer>,
}

#[derive(Deserialize)]
pub struct Answer {
    #[serde(alias = "rule")]
    pub query: Value,
    /// The query as Lucene shows it; none for a `regexp`, whose pattern Edgewit shows as it is written.
    pub shown: Option<String>,
    scores: String,
}

impl Answer {
    /// The scores to five places.
    pub fn rounded(&self) -> String {
        let hits = self.scores.split_whitespace().map(|hit| {
            let (id, score) = hit.split_once(':').unwrap();
            format!("{id}:{:.5}", score.parse::<f64>().unwrap())
        });
        hits.collect::<Vec<_>>().join(" ")
    }
}

pub struct Texts {
    _dir: TempDir,
    pub engine: Engine,
}

impl Texts {
    /// An index as `body` creates it with each of `texts` in every one of `fields`, a segment for five of them.
    pub fn new(body: &Value, texts: &[String], fields: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
        let engine = Engine::new(catalog, dir.path(), 15 << 20);
        engine.recover().unwrap();
        let created = CreateBody::parse(body.to_string().as_bytes()).unwrap();
        let mut meta = IndexMeta::new("i").unwrap();
        (meta.settings, meta.mappings) = (created.settings, created.mappings);
        engine.create_index(&meta).unwrap();
        for (id, text) in texts.iter().enumerate() {
            let source: Map<String, Value> = fields
                .iter()
                .map(|&field| (field.to_owned(), json!(text)))
                .collect();
            let source = json!(source).to_string();
            let id = id.to_string();
            let (_, shard) = engine.index_for("i", &id).unwrap();
            shard.write(&id, |_| Ok(Change::Index(source))).unwrap();
            if id.ends_with(['4', '9']) {
                engine.refresh("i").unwrap();
            }
        }
        engine.refresh("i").unwrap();
        Self { _dir: dir, engine }
    }

    pub fn write(&self, id: &str, source: &Value) {
        let (_, shard) = self.engine.index_for("i", id).unwrap();
        let source = source.to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
        self.engine.refresh("i").unwrap();
    }

    /// `id:score` for each hit of `query`, or `! ` and an error's reason.
    pub fn found(&self, query: &Value) -> String {
        self.found_with(query, false)
    }

    /// [`Self::found`], scored as `dfs_query_then_fetch` asks when `dfs` is true.
    pub fn found_with(&self, query: &Value, dfs: bool) -> String {
        let body = json!({"query": query, "size": 50});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let mut request = request::search(Some(&node), None, None).unwrap();
        request.dfs = dfs;
        let hits = match search(&self.engine.targets("i").unwrap(), &request) {
            Ok(found) => found.hits,
            Err(error) => {
                let cause = error.detail.and_then(|detail| detail.cause).unwrap();
                return format!("! {}", cause.reason);
            }
        };
        let mut hits: Vec<(u32, f64)> = hits
            .iter()
            .map(|hit| {
                let id = hit["_id"].as_str().unwrap().parse().unwrap();
                (id, hit["_score"].as_f64().unwrap())
            })
            .collect();
        hits.sort_by_key(|(id, _)| *id);
        let hits: Vec<String> = hits
            .iter()
            .map(|(id, score)| format!("{id}:{score:.5}"))
            .collect();
        hits.join(" ")
    }

    /// `query` as Lucene shows it.
    pub fn shown(&self, query: &Value) -> String {
        let targets = self.engine.targets("i").unwrap();
        describe(&parsed(query), &targets[0].0.mappings)
    }

    /// What `_explain` says of the document `id`.
    pub fn explained(&self, query: &Value, id: &str) -> (bool, Value) {
        let (meta, shard) = self.engine.index_for("i", id).unwrap();
        let explained = explain(&meta, &shard, &parsed(query), &Filters::new(), id);
        explained.unwrap().unwrap()
    }

    /// The text of the document `id` with the words marked that `query` looks for in `t`.
    pub fn marked(&self, query: &Value, id: &str) -> Value {
        let query = json!({"bool": {
            "must": [query], "filter": [{"ids": {"values": [id]}}],
        }});
        let highlight = json!({"pre_tags": "<", "post_tags": ">", "fields": {"t": {}}});
        let body = json!({"query": query, "highlight": highlight});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let found = search(&self.engine.targets("i").unwrap(), &request).unwrap();
        found.hits[0]["highlight"]["t"][0].clone()
    }
}

/// What the search asks for with `query`.
pub fn parsed(query: &Value) -> Query {
    query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap()
}

/// Asks each of the refused queries in `recorded`, a list of pairs of a query and OpenSearch's reason.
pub fn check_refused(recorded: &str, wrap: impl Fn(&str) -> String) {
    let refused: Vec<(String, String)> = serde_json::from_str(recorded).unwrap();
    for (query, why) in refused {
        let body = format!("{{\"query\": {}}}", wrap(&query));
        let body = json_tree::parse(&body).unwrap();
        let error = request::search(Some(&body), None, None).unwrap_err();
        let whole = json!(error.reason).to_string() + &format!("{:?}", error.detail);
        assert!(
            whole.contains(&why.replace('"', "\\\"")),
            "{query}: {why}, not {whole}"
        );
    }
}
