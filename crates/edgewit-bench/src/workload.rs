//! The comparison workload (`compare`): OpenSearch Benchmark's `http_logs` corpus with its index mapping cut to the
//! types both servers have, its search operations, and full-text queries on its `request` field.
//! <https://github.com/opensearch-project/opensearch-benchmark-workloads/tree/main/http_logs>

use serde_json::{Value, json};

use crate::sensors;

/// The index every server loads.
pub const INDEX: &str = "logs";

/// What is loaded and searched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    /// `http_logs`, this module.
    #[default]
    Logs,
    /// Generated sensor readings ([`sensors`]).
    Readings,
}

/// What the index holds, and how it is spread over the nodes of a cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub kind: Kind,
    pub shards: u32,
    pub replicas: u32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            kind: Kind::Logs,
            shards: 1,
            replicas: 0,
        }
    }
}

/// The `PUT /logs` body. For the logs it has `http_logs`' own mapping of the fields the corpus holds, `clientip` as `ip`
/// and `request.raw` with `ignore_above`.
pub fn index_body(layout: Layout) -> String {
    let properties = match layout.kind {
        Kind::Logs => json!({
            "@timestamp": {"type": "date", "format": "strict_date_optional_time||epoch_second"},
            "clientip": {"type": "ip"},
            "request": {"type": "text", "fields": {"raw": {"type": "keyword", "ignore_above": 256}}},
            "status": {"type": "integer"},
            "size": {"type": "integer"}
        }),
        Kind::Readings => sensors::properties(),
    };
    json!({
        "settings": {"number_of_shards": layout.shards, "number_of_replicas": layout.replicas},
        "mappings": {
            "dynamic": "strict",
            "properties": properties
        }
    })
    .to_string()
}

/// One `_bulk` body that indexes `lines` (one JSON document each) with generated ids.
pub fn bulk_body(lines: &[String]) -> String {
    let mut body = String::with_capacity(lines.iter().map(|line| line.len() + 16).sum());
    for line in lines {
        body.push_str("{\"index\":{}}\n");
        body.push_str(line.trim_end());
        body.push('\n');
    }
    body
}

/// A named search body.
pub struct Search {
    pub name: &'static str,
    pub body: Value,
}

pub(crate) fn search(name: &'static str, body: Value) -> Search {
    Search { name, body }
}

/// The searches of `kind`, in the order they run.
#[must_use]
pub fn searches(kind: Kind) -> Vec<Search> {
    match kind {
        Kind::Logs => of_logs(),
        Kind::Readings => sensors::searches(),
    }
}

/// `http_logs`' operations first (with `multi_terms` replaced by a `terms`
/// aggregation, which Quickwit has), then full text. Hourly histograms use `fixed_interval: 1h` and `match` its
/// operator in capitals: the same for OpenSearch and Edgewit, and the only spellings Quickwit takes.
fn of_logs() -> Vec<Search> {
    let day = json!({"gte": "1998-05-01T00:00:00Z", "lt": "1998-05-02T00:00:00Z"});
    let get_root = json!({"term": {"request.raw": {"value": "GET / HTTP/1.0"}}});
    let hourly = json!({"date_histogram": {"field": "@timestamp", "fixed_interval": "1h"}});
    vec![
        search("match-all", json!({"query": {"match_all": {}}})),
        search("term", json!({"query": get_root})),
        search(
            "multi-term-filter",
            json!({"query": {"bool": {"must": [get_root], "filter": [{"term": {"status": 200}}]}}}),
        ),
        search("range", json!({"query": {"range": {"@timestamp": day}}})),
        search(
            "200s-in-range",
            json!({"query": {"bool": {"must": [{"range": {"@timestamp": day}}, {"match": {"status": "200"}}]}}}),
        ),
        search(
            "400s-in-range",
            json!({"query": {"bool": {"must": [{"range": {"@timestamp": day}}, {"match": {"status": "400"}}]}}}),
        ),
        search(
            "hourly-agg",
            json!({"size": 0, "aggs": {"by_hour": hourly}}),
        ),
        search(
            "hourly-agg-with-filter-and-metrics",
            json!({"size": 0, "query": {"term": {"status": 200}}, "aggs": {"by_hour": {
                "date_histogram": {"field": "@timestamp", "fixed_interval": "1h"},
                "aggs": {"min_size": {"min": {"field": "size"}}, "max_size": {"max": {"field": "size"}},
                         "avg_size": {"avg": {"field": "size"}}}
            }}}),
        ),
        search(
            "status-terms-agg",
            json!({"size": 0, "aggs": {"status": {"terms": {"field": "status", "size": 20}}}}),
        ),
        search("desc-sort-size", json!({"sort": [{"size": "desc"}]})),
        search("asc-sort-size", json!({"sort": [{"size": "asc"}]})),
        search(
            "range-size",
            json!({"query": {"range": {"size": {"gte": 2000, "lte": 5000}}}}),
        ),
        search(
            "desc-sort-timestamp",
            json!({"sort": [{"@timestamp": "desc"}]}),
        ),
        search(
            "asc-sort-timestamp",
            json!({"sort": [{"@timestamp": "asc"}]}),
        ),
        search(
            "match-request",
            json!({"query": {"match": {"request": "images"}}}),
        ),
        search(
            "match-request-and",
            json!({"query": {"match": {"request": {"query": "english images gif", "operator": "AND"}}}}),
        ),
        search(
            "match-phrase-request",
            json!({"query": {"match_phrase": {"request": "english images"}}}),
        ),
        search(
            "multi-match-request",
            json!({"query": {"multi_match": {"query": "french index", "fields": ["request", "request.raw"]}}}),
        ),
        search(
            "prefix-request",
            json!({"query": {"prefix": {"request": "teams"}}}),
        ),
        search(
            "wildcard-request-raw",
            json!({"query": {"wildcard": {"request.raw": "*.gif HTTP/1.0"}}}),
        ),
        search(
            "match-with-sort",
            json!({"query": {"match": {"request": "images"}}, "sort": [{"@timestamp": "desc"}]}),
        ),
    ]
}

#[cfg(test)]
mod tests;
