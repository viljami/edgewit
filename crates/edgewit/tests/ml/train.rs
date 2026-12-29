//! Algorithms that learn from rows (ADR 0484), with the answers of OpenSearch 3.10.1.

use std::fmt::Write as _;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS, TASKS,
    setup::{App, app},
};

const TRAIN: &str = "/_plugins/_ml/_train/kmeans";
const BOTH: &str = "/_plugins/_ml/_train_predict/kmeans";

/// A node with the index `iris`: six documents near (1.5, 2) and six near (51, 100), and one more in `other` that has only `a`.
#[fixture]
async fn rows(#[future(awt)] app: App) -> App {
    let mut lines = String::new();
    for n in 0..12_i32 {
        let far = if n < 6 { (1.5, 2) } else { (50.5, 90) };
        let document = json!({"a": far.0 + f64::from(n) / 10.0, "b": far.1 + n, "s": "x", "c": if n < 6 { "small" } else { "large" },
            "o": {"p": 1}, "l": [1], "f": true});
        writeln!(
            lines,
            "{}\n{document}",
            json!({"index": {"_id": n.to_string()}})
        )
        .expect("text");
    }
    let sent = app.server.post("/iris/_bulk?refresh=true").text(lines);
    sent.content_type("application/json")
        .await
        .assert_status_ok();
    let other = "PUT /other/_doc/1?refresh=true";
    assert_eq!(app.call(other, Some(json!({"a": 2.5}))).await.0, 201);
    app
}

fn search(fields: &[&str]) -> Value {
    json!({"input_query": {"_source": fields, "size": 100}, "input_index": ["iris"]})
}

/// The rows `values` with one column, `a`.
fn data(values: &[f64]) -> Value {
    let row = |value: &f64| json!({"values": [{"column_type": "DOUBLE", "value": value}]});
    let rows: Vec<Value> = values.iter().map(row).collect();
    json!({"column_metas": [{"name": "a", "column_type": "DOUBLE"}], "rows": rows})
}

/// The groups that an answer puts the rows in.
fn groups(answer: &Value) -> Vec<i64> {
    let head = json!([{"name": "ClusterID", "column_type": "INTEGER"}]);
    assert_eq!(answer["status"], "COMPLETED", "{answer}");
    assert_eq!(answer["prediction_result"]["column_metas"], head);
    let rows = answer["prediction_result"]["rows"].as_array();
    let group = |row: &Value| {
        assert_eq!(row["values"][0]["column_type"], "INTEGER");
        row["values"][0]["value"].as_i64().expect("a group")
    };
    rows.expect("rows").iter().map(group).collect()
}

#[rstest]
#[tokio::test]
async fn documents_are_put_in_groups(#[future(awt)] rows: App) {
    let mut body = search(&["a", "b"]);
    body["parameters"] = json!({"centroids": 2, "iterations": 10, "distance_type": "EUCLIDEAN"});
    let answer = rows.done(&format!("POST {BOTH}"), body).await;
    assert_eq!(groups(&answer), [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]);
    let found = rows
        .done(&format!("POST {MODELS}/_search"), json!({}))
        .await;
    assert_eq!(found["hits"]["total"]["value"], 0, "no model is kept");
}

#[rstest]
#[tokio::test]
async fn a_model_is_trained_called_and_removed(#[future(awt)] rows: App) {
    let mut body = search(&["a"]);
    body["parameters"] = json!({"centroids": 2});
    let trained = rows.done(&format!("POST {TRAIN}"), body).await;
    assert_eq!(trained["status"], "COMPLETED");
    let id = trained["model_id"].as_str().expect("an id");
    let one = format!("{MODELS}/{id}");
    let shown = json!({"name": "KMEANS", "algorithm": "KMEANS", "model_version": "1.0.0",
        "model_state": "TRAINED", "is_hidden": false});
    assert_eq!(rows.seen(&one).await, shown);
    let asked = json!({"input_data": data(&[50.0, 2.0])});
    for path in [
        format!("{one}/_predict"),
        format!("/_plugins/_ml/_predict/kmeans/{id}"),
        format!("/_plugins/_ml/_predict/linear_regression/{id}"),
    ] {
        let said = rows.done(&format!("POST {path}"), asked.clone()).await;
        assert_eq!(groups(&said), [1, 0], "{path}");
    }
    let said = rows
        .done(&format!("POST {one}/_predict"), search(&["a"]))
        .await;
    assert_eq!(groups(&said).len(), 12);
    let unknown = json!({"input_data": {"column_metas": [{"name": "zz", "column_type": "DOUBLE"}],
        "rows": [{"values": [{"column_type": "DOUBLE", "value": 1.5}]}]}});
    let (status, refused) = rows
        .call(&format!("POST {one}/_predict"), Some(unknown))
        .await;
    let reason = refused["error"]["reason"].as_str().unwrap_or_default();
    assert_eq!(status, 400);
    assert_eq!(
        reason,
        "No features found: the model knows [a], and the rows have [zz]"
    );
    let (status, _) = rows.call(&format!("DELETE {one}"), None).await;
    assert_eq!(status, 200);
    let (status, _) = rows
        .call(&format!("POST {one}/_predict"), Some(asked))
        .await;
    assert_eq!(status, 404);
}

/// The task `id` once it is over, without what differs each time.
async fn over(app: &App, id: &str) -> Value {
    for _ in 0..200 {
        let mut task = app.seen(&format!("{TASKS}/{id}")).await;
        if task["state"] != "CREATED" {
            for name in ["create_time", "last_update_time", "worker_node"] {
                assert!(!task[name].take().is_null(), "{name}");
            }
            return task;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the task does not end");
}

#[rstest]
#[tokio::test]
async fn a_model_is_trained_beside_the_requests(#[future(awt)] rows: App) {
    let path = format!("POST {TRAIN}?async=true");
    let begun = rows.done(&path, search(&["a"])).await;
    assert_eq!(begun["status"], "CREATED");
    let mut task = over(&rows, begun["task_id"].as_str().expect("an id")).await;
    let id = task["model_id"].take();
    let model = format!("{MODELS}/{}", id.as_str().expect("a model"));
    assert_eq!(rows.seen(&model).await["model_state"], "TRAINED");
    let expected = json!({"model_id": null, "task_type": "TRAINING", "function_name": "KMEANS",
        "state": "COMPLETED", "input_type": "SEARCH_QUERY", "worker_node": null, "create_time": null,
        "last_update_time": null, "is_async": true});
    assert_eq!(task, expected);
}

#[rstest]
#[case::parameter(
    json!({"parameters": {"centroids": 0}, "input_data": data(&[1.5])}),
    "DATA_FRAME",
    "Unsupported algorithm: KMEANS"
)]
#[case::field(search(&["l"]), "SEARCH_QUERY", "unsupported type:java.util.ArrayList")]
#[case::index(
    json!({"input_query": {}, "input_index": ["nope"]}),
    "SEARCH_QUERY",
    "no such index [nope]"
)]
#[tokio::test]
async fn a_task_says_why_it_failed(
    #[future(awt)] rows: App,
    #[case] body: Value,
    #[case] input: &str,
    #[case] error: &str,
) {
    let begun = rows.done(&format!("POST {TRAIN}?async=true"), body).await;
    let task = over(&rows, begun["task_id"].as_str().expect("an id")).await;
    let expected = json!({"task_type": "TRAINING", "function_name": "KMEANS", "state": "FAILED",
        "input_type": input, "worker_node": null, "create_time": null, "last_update_time": null,
        "error": error, "is_async": true});
    assert_eq!(task, expected);
}

/// Trains `algorithm` with documents of `iris`, and gives what it says about two rows with the columns `a` and `b`.
async fn foretold(app: &App, algorithm: &str, fields: &[&str], parameters: Value) -> Value {
    let mut body = search(fields);
    body["parameters"] = parameters;
    let train = format!("POST /_plugins/_ml/_train/{algorithm}");
    let trained = app.done(&train, body).await;
    let id = trained["model_id"].as_str().expect("an id");
    let name = algorithm.to_uppercase();
    assert_eq!(
        app.seen(&format!("{MODELS}/{id}")).await["algorithm"],
        json!(name)
    );
    let row = |a: f64, b: i32| json!({"values": [{"column_type": "DOUBLE", "value": a}, {"column_type": "INTEGER", "value": b}]});
    let rows = json!({"input_data": {
        "column_metas": [{"name": "a", "column_type": "DOUBLE"}, {"name": "b", "column_type": "INTEGER"}],
        "rows": [row(1.5, 2), row(51.0, 100)],
    }});
    let predict = format!("POST /_plugins/_ml/_predict/{algorithm}/{id}");
    app.done(&predict, rows).await["prediction_result"].take()
}

#[rstest]
#[tokio::test]
async fn a_number_is_foretold(#[future(awt)] rows: App) {
    let parameters = json!({"target": "b", "learning_rate": 1.0});
    let said = foretold(&rows, "linear_regression", &["a", "b"], parameters).await;
    assert_eq!(
        said["column_metas"],
        json!([{"name": "b", "column_type": "DOUBLE"}])
    );
    let value = |at: usize| {
        said["rows"][at]["values"][0]["value"]
            .as_f64()
            .expect("a number")
    };
    assert!(
        value(0) < 15.0 && (85.0..115.0).contains(&value(1)),
        "{said}"
    );
}

#[rstest]
#[tokio::test]
async fn a_label_is_foretold(#[future(awt)] rows: App) {
    let parameters = json!({"target": "c"});
    let said = foretold(&rows, "logistic_regression", &["a", "b", "c"], parameters).await;
    let expected = json!({"column_metas": [{"name": "result", "column_type": "STRING"}], "rows": [
        {"values": [{"column_type": "STRING", "value": "small"}]},
        {"values": [{"column_type": "STRING", "value": "large"}]},
    ]});
    assert_eq!(said, expected);
}

const ARGUMENT: &str = "illegal_argument_exception";

#[rstest]
#[case::text(BOTH, search(&["a", "s"]), 500, "runtime_exception", "the value isn't Double type")]
#[case::object(BOTH, search(&["o"]), 400, ARGUMENT, "unsupported type:java.util.HashMap")]
#[case::all_fields(
    BOTH,
    json!({"input_query": {"_source": ["a", "f"]}, "input_index": ["iris"]}),
    500,
    "runtime_exception",
    "the value isn't Double type"
)]
#[case::nothing_found(
    BOTH,
    json!({"input_query": {"query": {"term": {"b": -1}}}, "input_index": ["iris"]}),
    400,
    ARGUMENT,
    "No document found"
)]
#[case::fields_differ(
    BOTH,
    json!({"input_query": {"_source": ["a", "b"], "sort": [{"b": {"order": "asc", "unmapped_type": "long"}}], "size": 100}, "input_index": ["*"]}),
    400,
    ARGUMENT,
    "input item map size is different in the map"
)]
#[case::missing_index(
    BOTH,
    json!({"input_query": {}, "input_index": ["nope"]}),
    404,
    "index_not_found_exception",
    "no such index [nope]"
)]
#[case::bad_query(
    BOTH,
    json!({"input_query": {"query": {"zz": {}}}, "input_index": ["iris"]}),
    400,
    "parsing_exception",
    "unknown query [zz]"
)]
#[case::nothing(
    TRAIN,
    json!({}),
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: input data can't be null;"
)]
#[case::no_groups(
    TRAIN,
    json!({"parameters": {"centroids": -1}, "input_data": data(&[1.5])}),
    400,
    ARGUMENT,
    "Unsupported algorithm: KMEANS"
)]
#[case::unknown("/_plugins/_ml/_train/zz", search(&["a"]), 400, ARGUMENT, "Wrong function name")]
#[case::regression_at_once(
    "/_plugins/_ml/_train_predict/linear_regression",
    search(&["a"]),
    400,
    ARGUMENT,
    "LINEAR_REGRESSION cannot train and predict at once: train a model, then ask it"
)]
#[case::no_target(
    "/_plugins/_ml/_train/linear_regression",
    search(&["a"]),
    400,
    ARGUMENT,
    "Empty target when generating dataset from data frame."
)]
#[case::unknown_pair("/_plugins/_ml/_train_predict/zz", search(&["a"]), 400, ARGUMENT, "Wrong function name")]
#[case::no_boolean(
    "/_plugins/_ml/_train/kmeans?async=zz",
    search(&["a"]),
    400,
    ARGUMENT,
    "Failed to parse value [zz] as only [true] or [false] are allowed."
)]
#[case::unknown_parameter(
    "/_plugins/_ml/_train/kmeans?zz",
    search(&["a"]),
    400,
    ARGUMENT,
    "request [/_plugins/_ml/_train/kmeans] contains unrecognized parameter: [zz]"
)]
#[tokio::test]
async fn what_cannot_be_learned(
    #[future(awt)] rows: App,
    #[case] path: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let (answered, answer) = rows.call(&format!("POST {path}"), Some(body)).await;
    let error = &answer["error"];
    assert_eq!(
        (answered, &error["type"], &error["reason"]),
        (status, &json!(kind), &json!(reason)),
        "{answer}"
    );
    assert_eq!(error["root_cause"][0]["type"], json!(kind));
}

#[rstest]
#[tokio::test]
async fn a_request_without_a_body(#[future(awt)] rows: App) {
    let (status, answer) = rows.call(&format!("POST {BOTH}"), None).await;
    assert_eq!(
        (status, &answer["error"]["reason"]),
        (400, &json!("request body is required"))
    );
}

#[rstest]
#[tokio::test]
async fn training_is_counted(#[future(awt)] rows: App) {
    rows.done(&format!("POST {BOTH}"), search(&["a"])).await;
    rows.call(&format!("POST {TRAIN}"), Some(search(&["s"])))
        .await;
    let stats = rows.seen("/_plugins/_ml/stats").await;
    let nodes = stats["nodes"].as_object().expect("nodes");
    let counts = &nodes.values().next().expect("a node")["algorithms"]["kmeans"];
    assert_eq!(
        counts["train_predict"]["ml_action_request_count"], 1,
        "{counts}"
    );
    assert_eq!(counts["train"]["ml_action_failure_count"], 1, "{counts}");
}
