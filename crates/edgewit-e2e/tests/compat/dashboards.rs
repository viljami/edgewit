//! What OpenSearch Dashboards 3.10 sends, as OpenSearch 3.10.1 answers it (M12 to M14): Discover's search with
//! highlighting and its surrounding-documents query, the saved-objects index (mapping options, `nested`
//! references, `simple_query_string`, `match_phrase_prefix`, `_update` with `_source`), Timeline's aggregation
//! `meta`, the index pattern wizard's `_resolve/index`, and the console's `GET /_mapping`, `/_aliases`,
//! `/_template`. The bodies are Dashboards' own, recorded from its requests.
//! <https://docs.opensearch.org/3.10/dashboards/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    grafana::{MINUTE, START, logs},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The highlight tags Dashboards asks for.
const PRE: &str = "@opensearch-dashboards-highlighted-field@";
const POST: &str = "@/opensearch-dashboards-highlighted-field@";

/// `POST /{index}/_search` with `body`, the answer without its `took`.
async fn search(index: &str, query: &str, body: &Value) -> Value {
    let mut answer = ok(
        "POST",
        &format!("/{index}/_search{query}"),
        Some(&body.to_string()),
    )
    .await;
    answer.as_object_mut().unwrap().remove("took");
    answer
}

/// `value` with `index` read as `{index}`, so one snapshot fits every run.
pub(crate) fn redacted(value: &Value, index: &str) -> Value {
    serde_json::from_str(&value.to_string().replace(index, "{index}")).unwrap()
}

#[tokio::test]
async fn discover_lists_highlights_and_buckets_documents() {
    let index = logs().await;
    let body = json!({
        "sort": [{"@timestamp": {"order": "desc", "unmapped_type": "boolean"}}],
        "size": 500,
        "version": true,
        "aggs": {"2": {"date_histogram": {
            "field": "@timestamp", "fixed_interval": "10m", "time_zone": "Europe/Helsinki", "min_doc_count": 1,
        }}},
        "stored_fields": ["*"],
        "script_fields": {},
        "docvalue_fields": [{"field": "@timestamp", "format": "date_time"}],
        "_source": {"excludes": []},
        "query": {"bool": {"must": [], "filter": [
            {"bool": {"should": [{"query_string": {"fields": ["message"], "query": "request*"}}], "minimum_should_match": 1}},
            {"range": {"@timestamp": {
                "gte": "2024-01-01T00:00:00.000Z", "lte": "2024-01-01T01:00:00.000Z", "format": "strict_date_optional_time",
            }}},
        ], "should": [], "must_not": []}},
        "highlight": {"pre_tags": [PRE], "post_tags": [POST], "fields": {"*": {}}, "fragment_size": 2_147_483_647},
    });
    let query = "?ignore_unavailable=true&track_total_hits=true&timeout=30000ms&preference=1&ignore_throttled=true";

    let answer = search(&index, query, &body).await;

    delete_index_quietly(&index).await;
    let hits = &answer["hits"]["hits"];
    assert_eq!(answer["hits"]["total"]["value"], 3, "{answer}");
    assert_eq!(
        hits[0]["highlight"],
        json!({"message": [format!("slow {PRE}request{POST}")]}),
        "{answer}"
    );
    assert_eq!(hits[0]["_version"], 1, "{answer}");
    assert_json_snapshot!(redacted(&answer, &index));
}

#[tokio::test]
async fn highlight_marks_the_words_each_query_matched() {
    let index = logs().await;
    let highlighted = |query: Value, highlight: Value| json!({"query": query, "highlight": highlight, "_source": false, "sort": [{"@timestamp": "asc"}]});
    let bodies = [
        highlighted(
            json!({"match": {"message": "request"}}),
            json!({"fields": {"message": {}}}),
        ),
        highlighted(
            json!({"bool": {"must": [{"match": {"message": "request"}}, {"term": {"level": "info"}}]}}),
            json!({"require_field_match": false, "fields": {"*": {}}}),
        ),
        highlighted(
            json!({"term": {"level": "error"}}),
            json!({"fields": {"level": {}, "message": {}}}),
        ),
        highlighted(
            json!({"match_phrase_prefix": {"message": "slow req"}}),
            json!({"post_tags": [">"], "fields": {"message": {}}}),
        ),
    ];

    let mut answers = Vec::new();
    for body in &bodies {
        let answer = search(&index, "", body).await;
        let marked: Vec<Value> = answer["hits"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| json!([hit["_id"], hit["highlight"]]))
            .collect();
        answers.push(marked);
    }

    delete_index_quietly(&index).await;
    assert_eq!(
        answers[2],
        [
            json!(["2", {"level": ["<em>error</em>"]}]),
            json!(["4", {"level": ["<em>error</em>"]}])
        ]
    );
    assert_json_snapshot!(answers);
}

#[tokio::test]
async fn bad_highlight_and_compound_queries_are_refused() {
    let index = logs().await;
    let bodies = [
        r#"{"highlight": {"bogus": 1, "fields": {}}}"#,
        r#"{"highlight": {"fields": {"message": {"bogus": 1}}}}"#,
        r#"{"highlight": {"pre_tags": ["<"], "fields": {}}}"#,
        r#"{"highlight": {"fields": {"message": {}}, "number_of_fragments": "x"}}"#,
        r#"{"query": {"bool": {"must": [{"constant_score": {}}]}}}"#,
        r#"{"query": {"nested": {"query": {"match_all": {}}}}}"#,
        r#"{"query": {"nested": {"path": "x"}}}"#,
        r#"{"stored_fields": ["_none_", "x"]}"#,
    ];

    let mut refusals = Vec::new();
    for body in bodies {
        refusals.push(refused("POST", &format!("/{index}/_search"), Some(body)).await);
    }

    delete_index_quietly(&index).await;
    assert_eq!(
        refusals[0],
        (
            400,
            "x_content_parse_exception".to_owned(),
            "[1:16] [highlight] unknown field [bogus]".to_owned()
        )
    );
    assert_json_snapshot!(refusals);
}

#[tokio::test]
async fn surrounding_documents_and_stored_fields() {
    let index = logs().await;
    let anchor = json!({
        "version": true, "size": 1,
        "sort": [{"@timestamp": {"order": "desc", "unmapped_type": "boolean"}}],
        "stored_fields": ["*"], "script_fields": {},
        "docvalue_fields": [{"field": "@timestamp", "format": "date_time"}],
        "_source": {"excludes": []},
        "query": {"bool": {"must": [{"constant_score": {"filter": {"ids": {"values": ["3"]}}}}],
            "filter": [], "should": [], "must_not": []}},
    });
    let boosted =
        json!({"query": {"constant_score": {"filter": {"term": {"level": "warn"}}, "boost": 2.5}}});
    let no_fields =
        json!({"stored_fields": "_none_", "version": true, "query": {"ids": {"values": ["1"]}}});

    let answers = [
        search(&index, "", &anchor).await,
        search(&index, "", &boosted).await,
        search(&index, "", &no_fields).await,
    ];

    delete_index_quietly(&index).await;
    assert_eq!(
        answers[1]["hits"]["hits"][0]["_score"], 2.5,
        "{}",
        answers[1]
    );
    assert_eq!(
        answers[2]["hits"]["hits"][0],
        json!({"_index": index, "_version": 1, "_score": 1.0})
    );
    assert_json_snapshot!(redacted(&json!(answers), &index));
}

#[tokio::test]
async fn timeline_reads_each_aggregation_meta() {
    let index = logs().await;
    let body = json!({"size": 0, "aggs": {"q": {
        "meta": {"type": "split"},
        "filters": {"filters": {"*": {"query_string": {"query": "*"}}}},
        "aggs": {"time_buckets": {
            "meta": {"type": "time_buckets"},
            "date_histogram": {
                "field": "@timestamp", "time_zone": "UTC", "min_doc_count": 0, "fixed_interval": "10m",
                "extended_bounds": {"min": START, "max": START + 30 * MINUTE - 1},
            },
            "aggs": {"avg(latency)": {"meta": {"n": [1, 2]}, "avg": {"field": "latency"}}},
        }},
    }}});

    let answer = search(&index, "", &body).await;

    delete_index_quietly(&index).await;
    let split = &answer["aggregations"]["q"];
    assert_eq!(split["meta"], json!({"type": "split"}), "{answer}");
    assert_eq!(
        split["buckets"]["*"]["time_buckets"]["meta"],
        json!({"type": "time_buckets"})
    );
    assert_json_snapshot!(answer["aggregations"]);
}

/// The saved-objects index Dashboards creates, trimmed to the mapping options it uses.
pub(crate) fn saved_objects_index() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "auto_expand_replicas": "0-1"},
        "mappings": {
            "dynamic": "strict",
            "_meta": {"migrationMappingPropertyHashes": {"config": "87aca8fdb053154f11383fce3dbf3edf"}},
            "properties": {
                "type": {"type": "keyword"},
                "updated_at": {"type": "date"},
                "references": {"type": "nested", "properties": {
                    "id": {"type": "keyword"}, "name": {"type": "keyword"}, "type": {"type": "keyword"},
                }},
                "config": {"dynamic": false, "properties": {"buildNum": {"type": "keyword"}}},
                "blob": {"type": "object", "enabled": false},
                "title": {"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}},
                "secret": {"type": "keyword", "index": false, "doc_values": false},
                "visualization": {"properties": {
                    "title": {"type": "text"}, "visState": {"type": "text", "index": false},
                }},
            },
        },
    })
}

#[tokio::test]
async fn saved_objects_index_keeps_its_mapping_options() {
    let index = unique_name("dashboards-kibana");
    assert_eq!(
        put_index(&index, Some(&saved_objects_index()))
            .await
            .status(),
        StatusCode::OK
    );
    let mapping = ok("GET", &format!("/{index}/_mapping"), None).await;
    let settings = ok(
        "GET",
        &format!("/{index}/_settings?flat_settings=true&filter_path=*.settings.index.auto_expand_replicas,*.settings.index.number_of_replicas"),
        None,
    )
    .await;
    let first = json!({
        "type": "visualization", "title": "Latency over time",
        "visualization": {"title": "Latency over time", "visState": "{}"},
        "references": [{"id": "logs-web", "name": "kibanaSavedObjectMeta.searchSourceJSON.index", "type": "index-pattern"}],
        "config": {"other": 1}, "blob": {"anything": {"goes": [1, "x"]}},
    });
    let (stored, _) = call(
        "PUT",
        &format!("/{index}/_doc/visualization:1?refresh=true"),
        Some(&first.to_string()),
    )
    .await;
    let strict = refused(
        "PUT",
        &format!("/{index}/_doc/x"),
        Some(r#"{"type": "visualization", "nope": 1}"#),
    )
    .await;
    let after = ok("GET", &format!("/{index}/_mapping"), None).await;
    let unmapped = [
        search(&index, "", &json!({"query": {"term": {"config.other": 1}}})).await,
        search(
            &index,
            "",
            &json!({"query": {"exists": {"field": "blob.anything"}}}),
        )
        .await,
    ];
    let bad = refused(
        "PUT",
        &format!("/{}", unique_name("dashboards-bad")),
        Some(r#"{"settings": {"auto_expand_replicas": "bogus"}}"#),
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(stored, StatusCode::CREATED);
    assert_eq!(
        mapping, after,
        "a disabled or non-dynamic object adds no fields"
    );
    assert_eq!(unmapped[0]["hits"]["total"]["value"], 0);
    assert_eq!(unmapped[1]["hits"]["total"]["value"], 0);
    assert_json_snapshot!(redacted(
        &json!({"mapping": mapping, "settings": settings, "strict": strict, "bad_setting": bad}),
        &index
    ));
}
