//! `GET /_cat/indices` as JSON (`?format=json`) and as OpenSearch's text table.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-indices/>
//!
//! Other tests' indices may exist on the shared server, so only rows under this test's own prefix are asserted.

use insta::assert_json_snapshot;
use reqwest::{StatusCode, header::CONTENT_TYPE};
use serde_json::{Value, json};

use crate::{
    documents::strict_index,
    index::{delete_index_quietly, get_index, put_index, unique_name},
    response::get,
    transcript::Transcript,
};

async fn create(name: &str) {
    let body = json!({"settings": {"number_of_replicas": 0}});
    assert_eq!(put_index(name, Some(&body)).await.status(), StatusCode::OK);
}

async fn cat_json(path_and_query: &str) -> (StatusCode, Value) {
    let response = get(path_and_query).await;
    let status = response.status();
    (status, response.json().await.unwrap())
}

async fn cat_text(path_and_query: &str) -> (StatusCode, String, String) {
    let response = get(path_and_query).await;
    let status = response.status();
    let content_type = response.headers()[CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    (status, content_type, response.text().await.unwrap())
}

fn is_size(text: &str) -> bool {
    let unit_at = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(unit_at);
    let mut parts = number.splitn(2, '.');
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    parts.next().is_some_and(digits)
        && parts.next().is_none_or(digits)
        && ["b", "kb", "mb", "gb", "tb", "pb"].contains(&unit)
}

fn row_names(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .filter_map(|row| row["index"].as_str())
        .collect()
}

#[tokio::test]
async fn cat_indices_json_describes_an_index() {
    let name = unique_name("cat-json");
    create(&name).await;
    let uuid = get_index(&name).await["settings"]["index"]["uuid"].clone();

    let (status, rows) = cat_json(&format!("/_cat/indices/{name}?format=json")).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    let [row] = rows.as_array().expect("array").as_slice() else {
        panic!("expected one row: {rows}");
    };
    let mut keys: Vec<&String> = row.as_object().unwrap().keys().collect();
    keys.sort();
    let mut expected = [
        "health",
        "status",
        "index",
        "uuid",
        "pri",
        "rep",
        "docs.count",
        "docs.deleted",
        "store.size",
        "pri.store.size",
    ];
    expected.sort_unstable();
    assert_eq!(keys, expected);
    for (key, value) in [
        ("health", json!("green")),
        ("status", json!("open")),
        ("index", json!(name)),
        ("uuid", uuid),
        ("pri", json!("1")),
        ("rep", json!("0")),
        ("docs.count", json!("0")),
        ("docs.deleted", json!("0")),
    ] {
        assert_eq!(row[key], value, "{key} in {row}");
    }
    for key in ["store.size", "pri.store.size"] {
        assert!(row[key].as_str().is_some_and(is_size), "{key} in {row}");
    }
}

#[tokio::test]
async fn cat_indices_json_resolves_and_selects_columns() {
    let prefix = unique_name("cat-multi");
    let [a, b] = ["a", "b"].map(|suffix| format!("{prefix}-{suffix}"));
    create(&a).await;
    create(&b).await;

    let glob = cat_json(&format!("/_cat/indices/{prefix}-*?format=json")).await;
    let nothing = cat_json(&format!("/_cat/indices/{prefix}-zzz*?format=json")).await;
    let missing = cat_json(&format!("/_cat/indices/{prefix}-missing?format=json")).await;
    let selected = cat_json("/_cat/indices?format=json&h=index,health").await;
    let all = cat_json("/_cat/indices?format=json").await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    let mut names = row_names(&glob.1);
    names.sort_unstable();
    assert_eq!(
        (glob.0, names),
        (StatusCode::OK, vec![a.as_str(), b.as_str()])
    );
    assert_eq!(nothing, (StatusCode::OK, json!([])));
    assert_eq!(missing.0, StatusCode::NOT_FOUND, "{}", missing.1);
    assert_eq!(missing.1["error"]["type"], "index_not_found_exception");
    assert_eq!(selected.0, StatusCode::OK);
    for row in selected.1.as_array().expect("array") {
        let mut keys: Vec<&String> = row.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["health", "index"], "{row}");
    }
    assert_eq!(all.0, StatusCode::OK);
    let all_names = row_names(&all.1);
    assert!(
        all_names.contains(&a.as_str()) && all_names.contains(&b.as_str()),
        "{}",
        all.1
    );
}

#[tokio::test]
async fn cat_indices_text_lists_one_line_per_index() {
    let name = unique_name("cat-text");
    create(&name).await;
    let uuid = get_index(&name).await["settings"]["index"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();

    let plain = cat_text(&format!("/_cat/indices/{name}")).await;
    let header = cat_text(&format!("/_cat/indices/{name}?v")).await;
    let selected = cat_text(&format!("/_cat/indices/{name}?v&h=index,pri")).await;

    delete_index_quietly(&name).await;
    let fields = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for (status, content_type, body) in [&plain, &header, &selected] {
        assert_eq!(*status, StatusCode::OK, "{body}");
        assert!(content_type.starts_with("text/plain"), "{content_type}");
        assert!(body.ends_with('\n'), "{body:?}");
    }
    let row = |line: &str| {
        let row = fields(line);
        assert_eq!(row.len(), 10, "{line}");
        assert_eq!(
            row[..8],
            ["green", "open", &name, &uuid, "1", "0", "0", "0"],
            "{line}"
        );
        assert!(row[8..].iter().all(|size| is_size(size)), "{line}");
    };
    let plain_lines: Vec<&str> = plain.2.lines().collect();
    assert_eq!(plain_lines.len(), 1, "{}", plain.2);
    row(plain_lines[0]);
    let header_lines: Vec<&str> = header.2.lines().collect();
    assert_eq!(header_lines.len(), 2, "{}", header.2);
    assert_eq!(
        fields(header_lines[0]),
        [
            "health",
            "status",
            "index",
            "uuid",
            "pri",
            "rep",
            "docs.count",
            "docs.deleted",
            "store.size",
            "pri.store.size"
        ]
    );
    row(header_lines[1]);
    let selected_lines: Vec<Vec<String>> = selected.2.lines().map(fields).collect();
    assert_eq!(
        selected_lines,
        [vec!["index", "pri"], vec![name.as_str(), "1"]]
    );
}

#[tokio::test]
async fn cat_indices_counts_refreshed_documents() {
    let mut t = Transcript::create("cat-count", &strict_index()).await;
    let columns = "/_cat/indices/{index}?format=json&h=docs.count";
    t.send("GET", columns, None).await;
    let body = "{\"index\":{\"_id\":\"1\"}}\n{\"title\":\"a\"}\n{\"index\":{\"_id\":\"2\"}}\n{\"title\":\"b\"}\n\
                {\"index\":{\"_id\":\"3\"}}\n{\"title\":\"c\"}\n{\"index\":{\"_id\":\"4\"}}\n{\"title\":\"d\"}\n";
    t.setup("POST", "/{index}/_bulk?refresh=true", body).await;
    let refreshed = t.send("GET", columns, None).await;
    t.send("PUT", "/{index}/_doc/5", Some(r#"{"title":"e"}"#))
        .await;
    let unrefreshed = t.send("GET", columns, None).await;
    t.send("DELETE", "/{index}/_doc/1?refresh=true", None).await;
    let deleted = t.send("GET", columns, None).await;
    let snapshot = t.finish().await;

    assert_eq!(refreshed[0]["docs.count"], "4", "{refreshed}");
    assert_eq!(unrefreshed[0]["docs.count"], "4", "{unrefreshed}");
    assert_eq!(deleted[0]["docs.count"], "4", "{deleted}");
    assert_json_snapshot!(snapshot);
}
