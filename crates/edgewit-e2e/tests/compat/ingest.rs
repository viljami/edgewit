//! Ingest pipelines, as OpenSearch 3.10.1 stores, simulates and runs them.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/index/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Stores `processors` as a new pipeline: its id.
async fn pipeline(processors: &Value) -> String {
    let id = unique_name("pipe");
    let body = json!({"processors": processors}).to_string();
    ok("PUT", &format!("/_ingest/pipeline/{id}"), Some(&body)).await;
    id
}

#[tokio::test]
async fn pipelines_are_stored_read_and_deleted() {
    let id = unique_name("pipe");
    let body = json!({"description": "d", "version": 3, "processors": [{"set": {"field": "a", "value": "{{b}}"}}]});
    let put = ok(
        "PUT",
        &format!("/_ingest/pipeline/{id}"),
        Some(&body.to_string()),
    )
    .await;
    let got = ok("GET", &format!("/_ingest/pipeline/{id}"), None).await;
    let (status, missing) = call("GET", &format!("/_ingest/pipeline/{id}-nope"), None).await;
    let deleted = ok("DELETE", &format!("/_ingest/pipeline/{id}"), None).await;
    let gone = refused("DELETE", &format!("/_ingest/pipeline/{id}"), None).await;

    assert_eq!(put, json!({"acknowledged": true}));
    assert_eq!(got, json!({ id.clone(): body }));
    assert_eq!((status.as_u16(), missing), (404, json!({})));
    assert_eq!(deleted, json!({"acknowledged": true}));
    assert_eq!(
        gone,
        (
            404,
            "resource_not_found_exception".to_owned(),
            format!("pipeline [{id}] is missing")
        )
    );
}

#[tokio::test]
async fn a_refused_pipeline_names_the_processor_and_the_option() {
    let path = format!("/_ingest/pipeline/{}", unique_name("pipe"));
    let cases = [
        (json!({}), "[processors] required property is missing"),
        (
            json!({"processors": [{"nope": {}}]}),
            "No processor type exists with name [nope]",
        ),
        (
            json!({"processors": [{"set": {"value": 1}}]}),
            "[field] required property is missing",
        ),
        (
            json!({"processors": [{"lowercase": {"field": 1}}]}),
            "[field] property isn't a string, but of type [java.lang.Integer]",
        ),
        (
            json!({"processors": [{"lowercase": {"field": "a", "foo": 1, "bar": 2}}]}),
            "processor [lowercase] doesn't support one or more provided configuration parameters [bar, foo]",
        ),
        (
            json!({"processors": [{"convert": {"field": "a", "type": "nope"}}]}),
            "[type] type [nope] not supported, cannot convert field.",
        ),
    ];
    for (body, reason) in cases {
        let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;
        assert_eq!(status.as_u16(), 400, "{body}");
        assert_eq!(answer["error"]["type"], "parse_exception", "{body}");
        assert_eq!(answer["error"]["reason"], reason, "{body}");
    }
    let (_, answer) = call(
        "PUT",
        &path,
        Some(r#"{"processors":[{"set":{"value":1}}]}"#),
    )
    .await;
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(
        (&cause["processor_type"], &cause["property_name"]),
        (&json!("set"), &json!("field"))
    );
}

#[tokio::test]
async fn writes_run_the_named_default_and_final_pipelines() {
    let first = pipeline(&json!([{"set": {"field": "first", "value": true}}])).await;
    let last = pipeline(&json!([{"set": {"field": "last", "value": true}}])).await;
    let dropping = pipeline(&json!([{"drop": {}}])).await;
    let failing = pipeline(&json!([{"fail": {"message": "bad {{a}}"}}])).await;
    let index = unique_name("ingest");
    let settings =
        json!({"settings": {"index.default_pipeline": first, "index.final_pipeline": last}});
    assert!(
        put_index(&index, Some(&settings))
            .await
            .status()
            .is_success()
    );

    call("PUT", &format!("/{index}/_doc/1?refresh=true"), Some("{}")).await;
    call(
        "PUT",
        &format!("/{index}/_doc/2?pipeline=_none&refresh=true"),
        Some("{}"),
    )
    .await;
    let dropped = ok(
        "PUT",
        &format!("/{index}/_doc/3?pipeline={dropping}"),
        Some("{}"),
    )
    .await;
    let failed = refused(
        "PUT",
        &format!("/{index}/_doc/4?pipeline={failing}"),
        Some(r#"{"a":1}"#),
    )
    .await;
    let missing = refused(
        "PUT",
        &format!("/{index}/_doc/5?pipeline={index}-nope"),
        Some("{}"),
    )
    .await;
    let one = ok("GET", &format!("/{index}/_doc/1"), None).await;
    let two = ok("GET", &format!("/{index}/_doc/2"), None).await;
    let shown = ok("GET", &format!("/{index}/_settings"), None).await;
    delete_index_quietly(&index).await;

    assert_eq!(one["_source"], json!({"first": true, "last": true}));
    assert_eq!(two["_source"], json!({"last": true}));
    assert_eq!(
        dropped,
        json!({"_index": index, "_id": "3", "_version": -3, "result": "noop",
               "_shards": {"total": 0, "successful": 0, "failed": 0}})
    );
    assert_eq!(
        failed,
        (
            500,
            "fail_processor_exception".to_owned(),
            "bad 1".to_owned()
        )
    );
    assert_eq!(
        missing,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("pipeline with id [{index}-nope] does not exist")
        )
    );
    assert_eq!(
        shown[&index]["settings"]["index"]["default_pipeline"],
        json!(first)
    );
}

#[tokio::test]
async fn a_final_pipeline_may_not_move_a_document() {
    let away = pipeline(&json!([{"set": {"field": "_index", "value": "elsewhere"}}])).await;
    let index = unique_name("ingest");
    let settings = json!({"settings": {"index.final_pipeline": away}});
    assert!(
        put_index(&index, Some(&settings))
            .await
            .status()
            .is_success()
    );

    let moved = refused("PUT", &format!("/{index}/_doc/1"), Some("{}")).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        moved,
        (
            500,
            "illegal_state_exception".to_owned(),
            format!("FINAL pipeline [{away}] can't change the target index")
        )
    );
}

#[tokio::test]
async fn bulk_items_report_what_their_pipelines_did() {
    let dropping = pipeline(&json!([{"drop": {}}])).await;
    let failing = pipeline(&json!([{"fail": {"message": "bad"}}])).await;
    let tagging = pipeline(&json!([{"set": {"field": "tagged", "value": true}}])).await;
    let index = unique_name("ingest");
    assert!(put_index(&index, None).await.status().is_success());
    let lines = [
        json!({"index": {"_index": index, "_id": "1", "pipeline": dropping}}),
        json!({"a": 1}),
        json!({"index": {"_index": index, "_id": "2", "pipeline": failing}}),
        json!({"a": 1}),
        json!({"create": {"_index": index, "_id": "3"}}),
        json!({"a": 1}),
    ];
    let body = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let answer = ok(
        "POST",
        &format!("/_bulk?pipeline={tagging}&refresh=true"),
        Some(&body),
    )
    .await;
    let tagged = ok("GET", &format!("/{index}/_doc/3"), None).await;
    delete_index_quietly(&index).await;

    // OpenSearch may answer the items of a bulk whose pipelines failed out of order, so they are compared by id.
    let mut items: Vec<(String, Value, Value)> = answer["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item.as_object()?.values().next())
        .map(|item| {
            (
                item["_id"].as_str().unwrap().to_owned(),
                item["status"].clone(),
                item["result"].clone(),
            )
        })
        .collect();
    items.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(answer["errors"], true);
    assert!(answer["ingest_took"].is_u64());
    assert_eq!(
        items,
        [
            ("1".to_owned(), json!(200), json!("noop")),
            ("2".to_owned(), json!(500), Value::Null),
            ("3".to_owned(), json!(201), json!("created")),
        ]
    );
    assert_eq!(tagged["_source"], json!({"a": 1, "tagged": true}));
}

/// The id a pipeline leaves must not be empty: each such operation of a `_bulk` fails alone.
#[tokio::test]
async fn an_empty_id_from_a_pipeline_is_refused() {
    let id = pipeline(&json!([{"set": {"field": "_id", "value": "{{id}}"}}])).await;
    let index = unique_name("ids");
    put_index(&index, None).await;
    let reason = "if _id is specified it must not be empty";

    let path = format!("/{index}/_doc/1?pipeline={id}");
    let one = refused("PUT", &path, Some("{}")).await;
    let lines = "{\"index\":{\"_id\":\"1\"}}\n{}\n{\"index\":{}}\n{\"id\":\"2\"}\n";
    let path = format!("/{index}/_bulk?pipeline={id}");
    let bulk = ok("POST", &path, Some(lines)).await;

    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(one, (400, kind, reason.to_owned()));
    assert_eq!(
        bulk["items"][0]["index"]["error"]["reason"], reason,
        "{bulk}"
    );
    assert_eq!(bulk["items"][1]["index"]["_id"], "2", "{bulk}");
    delete_index_quietly(&index).await;
    ok("DELETE", &format!("/_ingest/pipeline/{id}"), None).await;
}
