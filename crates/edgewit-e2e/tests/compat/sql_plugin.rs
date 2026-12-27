//! `_plugins/_sql/_explain`, the counts and the settings of SQL and PPL, and the data sources, as OpenSearch 3.10.1's SQL
//! plugin answers them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/#explain-api>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{changing_cluster, delete_index_quietly},
    refused_definitions::told,
    sql::people,
};

/// The operators of an explanation from the top; how the search is written is each server's own.
fn operators(answer: &Value) -> Vec<Value> {
    let mut found = Vec::new();
    let mut step = &answer["root"];
    while step.is_object() {
        let mut description = step["description"].clone();
        if let Some(request) = description.get_mut("request") {
            let text = request.as_str().unwrap_or_default();
            *request = text.split('(').next().into();
        }
        found.push(json!([step["name"], description]));
        step = &step["children"][0];
    }
    found
}

#[tokio::test]
async fn select_is_explained_as_operators() {
    let index = people("sql-explain").await;
    let project = |fields: &str| json!(["ProjectOperator", { "fields": fields }]);
    let ascending = |name: &str| json!({name: {"sortOrder": "ASC", "nullOrder": "NULL_FIRST"}});
    let descending = |name: &str| json!({name: {"sortOrder": "DESC", "nullOrder": "NULL_LAST"}});
    let scan = json!(["OpenSearchIndexScan", {"request": "OpenSearchQueryRequest"}]);
    let cases = [
        (
            "SELECT n, k FROM {} WHERE n > 1 AND k = 'a' ORDER BY n DESC LIMIT 5",
            json!([project("[n, k]"), scan]),
        ),
        (
            "SELECT n FROM {} LIMIT 5 OFFSET 2",
            json!([project("[n]"), scan]),
        ),
        ("SELECT DISTINCT k FROM {}", json!([project("[k]"), scan])),
        (
            "SELECT count(*), avg(n) FROM {} WHERE n < 5",
            json!([project("[count(*), avg(n)]"), scan]),
        ),
        (
            "SELECT n FROM {} ORDER BY abs(n)",
            json!([project("[n]"), ["SortOperator", {"sortList": ascending("abs(n)")}], scan]),
        ),
        (
            "SELECT k, sum(n) s FROM {} GROUP BY k HAVING sum(n) > 1 ORDER BY s LIMIT 3",
            json!([
                project("[k, sum(n)]"),
                ["TakeOrderedOperator", {"limit": 3, "offset": 0, "sortList": ascending("sum(n)")}],
                ["FilterOperator", {"conditions": ">(sum(n), 1)"}],
                scan,
            ]),
        ),
        (
            "SELECT upper(k), max(n) FROM {} GROUP BY upper(k) ORDER BY 2 DESC LIMIT 2 OFFSET 1",
            json!([
                project("[upper(k), max(n)]"),
                ["TakeOrderedOperator", {"limit": 2, "offset": 1, "sortList": descending("max(n)")}],
                scan,
            ]),
        ),
        (
            "SELECT 1",
            json!([project("[1]"), ["ValuesOperator", {"values": [[]]}]]),
        ),
    ];
    let mut answers = Vec::new();
    for (statement, _) in &cases {
        let body = json!({"query": statement.replace("{}", &index)}).to_string();
        let answer = ok("POST", "/_plugins/_sql/_explain", Some(&body)).await;
        answers.push(json!(operators(&answer)));
    }
    delete_index_quietly(&index).await;

    let expected: Vec<Value> = cases.into_iter().map(|(_, steps)| steps).collect();
    assert_eq!(answers, expected);
}

#[tokio::test]
async fn statements_that_cannot_be_explained_are_refused() {
    let invalid = "Invalid SQL query";
    let backend = "There was internal problem at backend";
    let cases = [
        (
            "",
            json!({}),
            400,
            "IllegalArgumentException",
            invalid,
            "Failed to parse request payload",
        ),
        (
            "?format=x",
            json!({"query": "SELECT 1"}),
            400,
            "IllegalArgumentException",
            invalid,
            "Failed to create executor due to unknown response format: x",
        ),
        (
            "",
            json!({"cursor": "n:00"}),
            500,
            "UnsupportedOperationException",
            backend,
            "Explain of a paged query continuation is not supported. Use `explain` for the initial query request.",
        ),
        (
            "",
            json!({"query": "SELECT 1", "fetch_size": 3}),
            500,
            "NotImplementedException",
            backend,
            "`explain` feature for paginated requests is not implemented yet.",
        ),
        (
            "",
            json!({"query": "SELEC"}),
            400,
            "SQLFeatureNotSupportedException",
            invalid,
            "Query must start with SELECT, DELETE, SHOW or DESCRIBE: SELEC",
        ),
    ];
    for (parameters, body, status, kind, reason, details) in cases {
        let path = format!("/_plugins/_sql/_explain{parameters}");
        let answer = call("POST", &path, Some(&body.to_string())).await;

        let error = json!({"type": kind, "reason": reason, "details": details});
        assert_eq!(
            answer.1,
            json!({"error": error, "status": status}),
            "{body}"
        );
        assert_eq!(answer.0.as_u16(), status);
    }
}

#[tokio::test]
async fn ppl_is_not_explained_in_an_unknown_format() {
    let body = json!({"query": "source=a"}).to_string();
    let (status, answer) = call("POST", "/_plugins/_ppl/_explain?format=csv", Some(&body)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        told(&answer["error"]),
        "illegal_argument_exception Failed to create executor due to unknown response format: csv"
    );
}

#[tokio::test]
async fn both_languages_show_the_same_counts() {
    let mut names = Vec::new();
    for (method, path) in [
        ("GET", "/_plugins/_sql/stats"),
        ("POST", "/_plugins/_sql/stats"),
        ("GET", "/_plugins/_ppl/stats"),
        ("POST", "/_plugins/_ppl/stats"),
    ] {
        let counts = ok(method, path, None).await;
        let counts = counts.as_object().cloned().unwrap_or_default();
        assert!(counts.values().all(Value::is_u64), "{counts:?}");
        names.push(counts.keys().cloned().collect::<Vec<_>>());
    }

    insta::assert_json_snapshot!("sql_counts", names[0]);
    assert!(names.iter().all(|other| *other == names[0]));
}

#[tokio::test]
async fn settings_of_other_parts_are_passed_over() {
    let changing = changing_cluster().await;
    let mut answers = Vec::new();
    for body in [
        r#"{"transient": {"plugins.sql.enabled": "true", "cluster.max_shards_per_node": "900"}}"#,
        r#"{"transient": {"plugins": {"sql": {"enabled": null}}}}"#,
        r#"{"transient": {"cluster.max_shards_per_node": "900"}}"#,
        r#"{"persistent": {"plugins.query.datasources.enabled": false}}"#,
        r#"{"persistent": {"plugins.sql.nope": 4}}"#,
        r#"{"transient": {"plugins.ppl.enabled": "x"}}"#,
        "{}",
        "",
    ] {
        let body = Some(body).filter(|body| !body.is_empty());
        let (status, answer) = call("PUT", "/_plugins/_query/settings", body).await;
        let shown = if status == StatusCode::OK {
            answer
        } else {
            told(&answer["error"]).into()
        };
        answers.push(json!([status.as_u16(), shown]));
    }
    drop(changing);

    let nothing =
        "action_request_validation_exception Validation Failed: 1: no settings to update;";
    assert_eq!(
        answers,
        [
            json!([200, {"acknowledged": true, "persistent": {}, "transient": {"plugins": {"sql": {"enabled": "true"}}}}]),
            json!([200, {"acknowledged": true, "persistent": {}, "transient": {}}]),
            json!([400, nothing]),
            json!([400, nothing]),
            json!([
                400,
                "settings_exception persistent setting [plugins.sql.nope], not recognized"
            ]),
            json!([
                400,
                "illegal_argument_exception Failed to parse value [x] as only [true] or [false] are allowed."
            ]),
            json!([400, nothing]),
            json!([400, "parse_exception request body is required"]),
        ]
    );
}

#[tokio::test]
async fn there_are_no_data_sources() {
    let list = ok("GET", "/_plugins/_query/_datasources", None).await;
    let read = call("GET", "/_plugins/_query/_datasources/nope", None).await;
    let deleted = call("DELETE", "/_plugins/_query/_datasources/nope", None).await;

    let missing = |details: &str| {
        let error = json!({"type": "DataSourceNotFoundException", "reason": "There was internal problem at backend",
                           "details": details});
        (
            StatusCode::NOT_FOUND,
            json!({"status": 404, "error": error}),
        )
    };
    assert_eq!(list, json!([]));
    assert_eq!(read, missing("DataSource with name nope doesn't exist."));
    assert_eq!(deleted, missing("Datasource with name: nope doesn't exist"));
}
