//! OpenSearch Dashboards against Edgewit, end to end (M12 to M14): a real Dashboards in Docker connects to
//! `EDGEWIT_URL`, migrates its saved-objects index there, and saves, finds and loads index patterns,
//! visualizations and a dashboard. Discover's search, a visualization's aggregations and a Timeline expression run
//! through Dashboards' own server. Needs Docker and a Dashboards that reaches `EDGEWIT_URL` over the host network.
//!
//! `DASHBOARDS_IMAGE` overrides the image.

#[path = "../common/logs.rs"]
mod logs;
mod stack;

use reqwest::StatusCode;
use serde_json::{Value, json};

use logs::logs_index;
use stack::Dashboards;

/// The highlight tags Discover asks for.
const PRE: &str = "@opensearch-dashboards-highlighted-field@";
const POST: &str = "@/opensearch-dashboards-highlighted-field@";

/// A saved visualization of `kind` with `aggs` on the index pattern `logs`.
fn visualization(id: &str, title: &str, kind: &str, aggs: &Value) -> Value {
    let state = json!({"title": title, "type": kind, "params": {}, "aggs": aggs});
    json!({
        "type": "visualization", "id": id,
        "attributes": {
            "title": title, "visState": state.to_string(), "uiStateJSON": "{}", "description": "", "version": 1,
            "kibanaSavedObjectMeta": {"searchSourceJSON": json!({
                "indexRefName": "kibanaSavedObjectMeta.searchSourceJSON.index",
                "query": {"query": "", "language": "kuery"}, "filter": [],
            }).to_string()},
        },
        "references": [{"name": "kibanaSavedObjectMeta.searchSourceJSON.index", "type": "index-pattern", "id": "logs"}],
    })
}

/// Two visualizations and a dashboard holding both.
fn saved_objects() -> Value {
    let count =
        json!({"id": "1", "enabled": true, "type": "count", "schema": "metric", "params": {}});
    let services = json!({"id": "2", "enabled": true, "type": "terms", "schema": "segment",
        "params": {"field": "service", "size": 5, "order": "desc", "orderBy": "1"}});
    let latency = json!({"id": "1", "enabled": true, "type": "avg", "schema": "metric", "params": {"field": "latency"}});
    let panels: Vec<Value> = ["v-services", "v-latency"]
        .iter()
        .enumerate()
        .map(|(n, _)| json!({"version": "3.10.0", "panelIndex": n.to_string(), "panelRefName": format!("panel_{n}"),
            "gridData": {"x": n * 24, "y": 0, "w": 24, "h": 15, "i": n.to_string()}, "embeddableConfig": {}}))
        .collect();
    json!([
        visualization("v-services", "Lines by service", "pie", &json!([count, services])),
        visualization("v-latency", "Latency", "metric", &json!([latency])),
        {"type": "dashboard", "id": "d-logs", "attributes": {
            "title": "Logs overview", "hits": 0, "description": "", "panelsJSON": Value::Array(panels).to_string(),
            "optionsJSON": "{}", "version": 1, "timeRestore": false,
            "kibanaSavedObjectMeta": {"searchSourceJSON": "{\"query\":{\"query\":\"\",\"language\":\"kuery\"},\"filter\":[]}"},
        }, "references": [
            {"name": "panel_0", "type": "visualization", "id": "v-services"},
            {"name": "panel_1", "type": "visualization", "id": "v-latency"},
        ]},
    ])
}

/// Discover's search for error lines over the last hour, with highlighting and its histogram.
fn discover(query: &str) -> Value {
    json!({
        "sort": [{"@timestamp": {"order": "desc", "unmapped_type": "boolean"}}],
        "size": 500, "version": true,
        "aggs": {"2": {"date_histogram": {"field": "@timestamp", "fixed_interval": "30s", "time_zone": "UTC", "min_doc_count": 1}}},
        "stored_fields": ["*"], "script_fields": {},
        "docvalue_fields": [{"field": "@timestamp", "format": "date_time"}],
        "_source": {"excludes": []},
        "query": {"bool": {"must": [], "filter": [
            {"bool": {"should": [{"match": {"level": query}}], "minimum_should_match": 1}},
            {"range": {"@timestamp": {"gte": "now-1h", "lte": "now"}}},
        ], "should": [], "must_not": []}},
        "highlight": {"pre_tags": [PRE], "post_tags": [POST], "fields": {"*": {}}, "fragment_size": 2_147_483_647},
    })
}

/// The last hour as ISO times, the only form Timeline reads.
fn last_hour() -> (String, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let iso = |millis: u128| {
        chrono::DateTime::from_timestamp_millis(i64::try_from(millis).unwrap())
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let millis = now.as_millis();
    (iso(millis - 3_600_000), iso(millis))
}

/// The ids of a `_find` answer's saved objects.
fn ids(found: &Value) -> Vec<&str> {
    found["saved_objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|object| object["id"].as_str())
        .collect()
}

/// Dashboards' index pattern wizard: it resolves the index and lists its fields; then the pattern is saved.
async fn index_pattern(osd: &Dashboards, index: &str) {
    let pattern =
        json!({"attributes": {"title": index, "timeFieldName": "@timestamp", "fields": "[]"}});
    let (status, saved) = osd
        .send(
            "POST",
            "/api/saved_objects/index-pattern/logs?overwrite=true",
            &pattern,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, resolved) = osd
        .get(&format!(
            "/internal/index-pattern-management/resolve_index/{index}*"
        ))
        .await;
    assert_eq!(resolved["indices"][0]["name"], index, "{resolved}");
    let (_, fields) = osd
        .get(&format!(
            "/api/index_patterns/_fields_for_wildcard?pattern={index}"
        ))
        .await;
    let names: Vec<&str> = fields["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["name"].as_str())
        .collect();
    for field in ["@timestamp", "level", "service", "latency", "message"] {
        assert!(names.contains(&field), "{field} in {fields}");
    }
}

/// Visualizations and a dashboard save, are found by title and by reference, change and load.
async fn saved_objects_round_trip(osd: &Dashboards) {
    let (status, created) = osd
        .send(
            "POST",
            "/api/saved_objects/_bulk_create?overwrite=true",
            &saved_objects(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let (_, by_title) = osd
        .get("/api/saved_objects/_find?type=visualization&search_fields=title&search=Latenc*")
        .await;
    assert!(ids(&by_title).contains(&"v-latency"), "{by_title}");
    assert!(!ids(&by_title).contains(&"v-services"), "{by_title}");
    let reference = "%7B%22type%22%3A%22visualization%22%2C%22id%22%3A%22v-latency%22%7D";
    let (_, by_reference) = osd
        .get(&format!(
            "/api/saved_objects/_find?type=dashboard&has_reference={reference}"
        ))
        .await;
    assert_eq!(ids(&by_reference), ["d-logs"], "{by_reference}");
    let rename = json!({"attributes": {"title": "Latency of every line"}});
    let (status, renamed) = osd
        .send("PUT", "/api/saved_objects/visualization/v-latency", &rename)
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    let (_, loaded) = osd.get("/api/saved_objects/visualization/v-latency").await;
    assert_eq!(
        loaded["attributes"]["title"], "Latency of every line",
        "{loaded}"
    );
}

/// Discover's search, a pie chart's aggregation and a Timeline expression, through Dashboards' server.
async fn searches(osd: &Dashboards, index: &str) {
    let errors = osd.search(index, &discover("error")).await;
    assert_eq!(errors["hits"]["total"], 2, "{errors}");
    assert_eq!(
        errors["hits"]["hits"][0]["_source"]["message"], "timeout",
        "{errors}"
    );
    assert_eq!(
        errors["hits"]["hits"][0]["highlight"],
        json!({"level": [format!("{PRE}error{POST}")]}),
        "{errors}"
    );
    let buckets = errors["aggregations"]["2"]["buckets"].as_array().unwrap();
    assert_eq!(
        buckets
            .iter()
            .map(|b| b["doc_count"].as_u64().unwrap())
            .sum::<u64>(),
        2,
        "{errors}"
    );

    let pie = json!({"size": 0, "query": {"range": {"@timestamp": {"gte": "now-1h"}}},
        "aggs": {"2": {"terms": {"field": "service", "order": {"_count": "desc"}, "size": 5}}}});
    let sliced = osd.search(index, &pie).await;
    assert_eq!(
        sliced["aggregations"]["2"]["buckets"],
        json!([{"key": "a", "doc_count": 3}, {"key": "b", "doc_count": 3}]),
        "{sliced}"
    );

    let (from, to) = last_hour();
    let sheet = json!({"sheet": [format!(".es(index={index}, timefield=@timestamp)")],
        "time": {"from": from, "to": to, "interval": "1m", "timezone": "UTC"}});
    let (status, timeline) = osd.send("POST", "/api/timeline/run", &sheet).await;
    assert_eq!(status, StatusCode::OK, "{timeline}");
    let points = timeline["sheet"][0]["list"][0]["data"].as_array().unwrap();
    let total: f64 = points.iter().filter_map(|point| point[1].as_f64()).sum();
    assert!(
        (total - 6.0).abs() < f64::EPSILON,
        "six lines on the timeline: {timeline}"
    );
}

#[tokio::test]
async fn opensearch_dashboards_runs_on_edgewit() {
    let index = logs_index("dashboards").await;
    let osd = Dashboards::start().await;
    index_pattern(&osd, &index).await;
    saved_objects_round_trip(&osd).await;
    searches(&osd, &index).await;

    osd.stop().await;
    logs::delete_index(&index).await;
}
