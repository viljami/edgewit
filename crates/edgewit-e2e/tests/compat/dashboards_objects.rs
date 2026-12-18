//! OpenSearch Dashboards' saved-object searches and updates, its index pattern wizard and its console, as
//! OpenSearch 3.10.1 answers them (M12). See [`super::dashboards`] for the index Dashboards creates.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    dashboards::{redacted, saved_objects_index},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A saved-objects index holding two visualizations, the second referring to a saved search.
async fn saved_objects() -> String {
    let index = unique_name("dashboards-objects");
    assert_eq!(
        put_index(&index, Some(&saved_objects_index()))
            .await
            .status(),
        StatusCode::OK
    );
    let objects = [
        (
            "visualization:1",
            json!({"type": "visualization", "title": "Latency over time",
            "references": [{"id": "logs-web", "name": "a", "type": "index-pattern"}]}),
        ),
        (
            "visualization:2",
            json!({"type": "visualization", "title": "Requests by level",
            "references": [{"id": "logs-web", "name": "a", "type": "index-pattern"}, {"id": "other", "name": "b", "type": "search"}]}),
        ),
    ];
    for (id, object) in objects {
        let (status, answer) = call(
            "PUT",
            &format!("/{index}/_doc/{id}?refresh=true"),
            Some(&object.to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// `POST /{index}/_search{query}` with `body`: its hits, as `[_id, rest of the hit]`, and `hits.total`.
async fn found(index: &str, query: &str, body: &Value) -> Value {
    let answer = ok(
        "POST",
        &format!("/{index}/_search{query}"),
        Some(&body.to_string()),
    )
    .await;
    json!({"total": answer["hits"]["total"], "hits": answer["hits"]["hits"]})
}

#[tokio::test]
async fn saved_object_searches_find_by_reference_title_and_prefix() {
    let index = saved_objects().await;
    let by_title = json!({"sort": [{"title.keyword": "asc"}]});
    let reference = json!({
        "seq_no_primary_term": true, "sort": [{"title.keyword": "asc"}],
        "query": {"bool": {"filter": [{"nested": {"path": "references", "query": {"bool": {"must": [
            {"term": {"references.id": "other"}}, {"term": {"references.type": "search"}},
        ]}}}}]}},
    });
    let simple = json!({"sort": [{"title.keyword": "asc"}],
        "query": {"simple_query_string": {"query": "Latenc*", "fields": ["title"], "default_operator": "OR"}}});
    let either = json!({"sort": [{"title.keyword": "asc"}], "query": {"bool": {"should": [
        {"match_phrase_prefix": {"title": "requests by le"}},
        {"simple_query_string": {"query": "\"Latency over\" -foo", "fields": ["title^3", "type"]}},
    ]}}});

    let answers = [
        found(
            &index,
            "?rest_total_hits_as_int=true&size=10&from=0&_source=title,type",
            &reference,
        )
        .await,
        found(
            &index,
            "?rest_total_hits_as_int=true&_source_includes=title",
            &simple,
        )
        .await,
        found(
            &index,
            "?rest_total_hits_as_int=true&_source_excludes=references",
            &either,
        )
        .await,
        found(&index, "?_source=false", &by_title).await,
    ];

    delete_index_quietly(&index).await;
    assert_eq!(answers[0]["total"], 1);
    assert_eq!(answers[0]["hits"][0]["_id"], "visualization:2");
    assert_eq!(
        answers[1]["hits"][0]["_source"],
        json!({"title": "Latency over time"})
    );
    assert_eq!(answers[2]["total"], 2);
    assert_json_snapshot!(redacted(&json!(answers), &index));
}

#[tokio::test]
async fn update_answers_with_the_filtered_source() {
    let index = saved_objects().await;

    let includes = ok(
        "POST",
        &format!("/{index}/_update/visualization:2?refresh=wait_for&_source_includes=title"),
        Some(r#"{"doc": {"title": "Requests by service"}}"#),
    )
    .await;
    let whole = ok(
        "POST",
        &format!("/{index}/_update/visualization:2?_source=true"),
        Some(r#"{"doc": {"type": "visualization"}}"#),
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(
        includes["get"]["_source"],
        json!({"title": "Requests by service"})
    );
    assert_eq!(whole["get"]["found"], true);
    assert_json_snapshot!(redacted(&json!([includes, whole]), &index));
}

#[tokio::test]
async fn index_pattern_wizard_resolves_indices_and_aliases() {
    let index = saved_objects().await;
    let alias = format!("{index}-alias");
    ok(
        "POST",
        "/_aliases",
        Some(&json!({"actions": [{"add": {"index": index, "alias": alias}}]}).to_string()),
    )
    .await;

    let answers = [
        ok("GET", &format!("/_resolve/index/{index}*"), None).await,
        ok("GET", &format!("/_resolve/index/{index}"), None).await,
        ok("GET", &format!("/_resolve/index/{alias}"), None).await,
        ok(
            "GET",
            &format!("/_resolve/index/{index},{index}-nope"),
            None,
        )
        .await,
        ok("GET", &format!("/_resolve/index/{index}-nope*"), None).await,
        ok("GET", "/_resolve/index/_all", None).await,
    ];
    let one = ok("GET", &format!("/{index}/_mapping"), None).await;
    let every = ok("GET", "/_mapping", None).await;
    let aliases = ok("GET", "/_aliases", None).await;
    let legacy = ok("GET", "/_template", None).await;

    delete_index_quietly(&index).await;
    assert_eq!(every[&index], one[&index]);
    assert_eq!(aliases[&index], json!({"aliases": {alias.clone(): {}}}));
    assert_eq!(legacy, json!({}));
    assert_eq!(
        answers[5],
        json!({"indices": [], "aliases": [], "data_streams": []})
    );
    assert_json_snapshot!(redacted(&json!(answers), &index));
}

#[tokio::test]
async fn cat_templates_lists_composable_templates() {
    let name = unique_name("dashboards-tpl");
    let body = json!({
        "index_patterns": [format!("{name}-a-*"), format!("{name}-b-*")], "priority": 7, "version": 3,
        "template": {"settings": {"number_of_shards": 1}},
    });
    ok(
        "PUT",
        &format!("/_index_template/{name}"),
        Some(&body.to_string()),
    )
    .await;

    let json_rows = ok("GET", &format!("/_cat/templates/{name}?format=json"), None).await;
    let (_, text) = call("GET", &format!("/_cat/templates/{name}?v"), None).await;
    let missing = ok(
        "GET",
        &format!("/_cat/templates/{name}-nope?format=json"),
        None,
    )
    .await;

    call("DELETE", &format!("/_index_template/{name}"), None).await;
    assert_eq!(json_rows[0]["order"], "7", "{json_rows}");
    assert_eq!(missing, json!([]));
    let header: Vec<&str> = text
        .as_str()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    assert_eq!(
        header,
        ["name", "index_patterns", "order", "version", "composed_of"]
    );
    assert_json_snapshot!(redacted(&json_rows, &name));
}

#[tokio::test]
async fn filter_path_keeps_or_drops_the_named_parts() {
    let index = saved_objects().await;
    let paths = [
        "hits.hits._id,hits.total",
        "-hits.hits._source,-took,-_shards,-timed_out",
        "**._id",
        "hits.hits.*id*",
        "nothing.here",
    ];

    let mut answers = Vec::new();
    for path in paths {
        let query = format!("/{index}/_search?filter_path={path}&size=1&q=title:latency");
        answers.push(ok("GET", &query, None).await);
    }

    delete_index_quietly(&index).await;
    assert_eq!(
        answers[2],
        json!({"hits": {"hits": [{"_id": "visualization:1"}]}})
    );
    assert_eq!(answers[4], json!({}));
    assert_json_snapshot!(redacted(&json!(answers), &index));
}

#[tokio::test]
async fn search_index_options_follow_opensearch() {
    let index = saved_objects().await;
    let searches = [
        format!("/{index},{index}-nope/_search?ignore_unavailable=true&size=0"),
        format!("/{index}-nope/_search?ignore_unavailable=true&size=0"),
        format!("/{index}-nope*/_search?allow_no_indices=false&size=0"),
        format!("/{index}/_search?expand_wildcards=open,bogus&size=0"),
        format!("/{index}/_search?ignore_throttled=maybe&size=0"),
        format!("/{index}/_search?ignore_unavailable=maybe&size=0"),
    ];

    let mut answers = Vec::new();
    for path in &searches {
        let (status, mut answer) = call("GET", path, None).await;
        if let Some(object) = answer.as_object_mut() {
            object.remove("took");
        }
        // OpenSearch's `caused_by` repeats its JVM parser's message, which Edgewit leaves out (ADR 0006).
        if let Some(error) = answer["error"].as_object_mut() {
            error.remove("caused_by");
        }
        answers.push(json!([status.as_u16(), answer]));
    }

    delete_index_quietly(&index).await;
    assert_eq!(answers[0][1]["hits"]["total"]["value"], 2);
    assert_eq!(answers[2][0], 404);
    assert_json_snapshot!(redacted(&json!(answers), &index));
}
