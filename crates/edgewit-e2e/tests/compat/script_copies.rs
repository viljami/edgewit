//! Painless scripts in `_update_by_query` and `_reindex`, as OpenSearch 3.10.1 runs them. ADR 0486 has what they answer
//! otherwise.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_updates::{documents, index, line},
};

/// What `index` has: each document with its routing and its version.
async fn left(index: &str) -> Vec<String> {
    let path = format!("/{index}/_search?version=true&sort=n&size=20");
    let found = ok("GET", &path, None).await;
    let hits = found["hits"]["hits"].as_array().unwrap().iter();
    let shown = hits.map(|hit| {
        let (id, routing) = (&hit["_id"], &hit["_routing"]);
        format!("{id} {routing} {} {}", hit["_version"], hit["_source"])
    });
    let mut shown: Vec<String> = shown.collect();
    shown.sort();
    shown
}

#[tokio::test]
async fn a_script_updates_what_a_query_finds() {
    let index = index("scripted-by-query").await;
    let second = |then: &str| format!("if (ctx._source.n == 2) {{ {then} }}");
    let scripts = [
        json!("ctx._source.n += 10"),
        json!({"source": "ctx._source.t = params.t", "params": {"t": ["x"]}}),
        json!(second("ctx.op = 'NOOP'")),
        json!(second("ctx.op = 'delete'") + " else { ctx._source.v = ctx._version }"),
        json!(second("ctx._source.n = 'abc'")),
        json!("ctx._source.k = ctx.keySet().stream().sorted().collect(Collectors.toList())"),
        json!("ctx.op = 'none'"),
        json!("ctx.op = null"),
        json!(second("ctx._source.zz.y = 1")),
        json!("ctx._index = 'a'"),
        json!("ctx._id = 'a'"),
        json!("ctx._version = 5"),
        json!("ctx._routing = 'a'"),
        json!("ctx.other = 1"),
        json!(5),
        json!({}),
        json!({"source": "1", "lang": "zz"}),
        json!({"source": 5}),
        json!({"source": "1", "params": 5}),
        json!({"id": "no-such-script"}),
        json!({"id": "a", "lang": "painless"}),
        Value::Null,
    ];

    let mut answers = Vec::new();
    for script in &scripts {
        documents(&index).await;
        let before = ok("GET", &format!("/{index}/_doc/1"), None).await;
        let body = json!({"script": script}).to_string();
        let path = format!("/{index}/_update_by_query?refresh=true");
        let answer = call("POST", &path, Some(&body)).await;
        let after = ok("GET", &format!("/{index}/_doc/1"), None).await;
        let version = |of: &Value| of["_version"].as_i64().unwrap();
        let writes = version(&after) - version(&before);
        let found = ok("GET", &format!("/{index}/_search?sort=n"), None).await;
        let hits = found["hits"]["hits"].as_array().unwrap().iter();
        let sources: Vec<String> = hits.map(|hit| hit["_source"].to_string()).collect();
        let sources = sources.join(" ");
        answers.push(format!(
            "{script}\n  {}\n  {writes}: {sources}",
            line(answer)
        ));
    }

    delete_index_quietly(&index).await;
    let answers = answers.join("\n").replace(&index, "index");
    insta::assert_snapshot!("script_by_query", answers);
}

#[tokio::test]
async fn a_script_changes_what_is_copied() {
    let source = index("scripted-source").await;
    let (to, other) = (unique_name("scripted-to"), unique_name("scripted-other"));
    let second = |then: &str| format!("if (ctx._source.n == 2) {{ {then} }}");
    let elsewhere = second(&format!("ctx._index = '{other}'"));
    let cases = [
        ("ctx._source.n += 10", json!({})),
        (&second("ctx.op = 'noop'"), json!({})),
        (&second("ctx.op = 'delete'"), json!({})),
        (&elsewhere, json!({})),
        ("ctx._index = null", json!({})),
        ("ctx._id = 'x' + ctx._id", json!({})),
        ("ctx._id = 5 + ctx._source.n", json!({})),
        ("ctx._routing = 'q'", json!({"routing": "=z"})),
        ("ctx._source.r = ctx._routing", json!({"routing": "=z"})),
        ("ctx._routing = null", json!({})),
        ("ctx._version = 7", json!({"version_type": "external"})),
        ("ctx._version = null", json!({"version_type": "external"})),
        ("ctx._version = 7", json!({})),
        ("ctx._version = 'a'", json!({})),
        ("ctx._version = 1.5", json!({})),
        ("ctx.op = 'zz'", json!({})),
        ("ctx.other = 1", json!({})),
        ("ctx._source.zz.y = 1", json!({})),
        (
            "ctx._source = ['n': ctx._version]",
            json!({"version_type": "external"}),
        ),
    ];

    let mut answers = Vec::new();
    for (script, dest) in &cases {
        delete_index_quietly(&to).await;
        delete_index_quietly(&other).await;
        for name in [&to, &other] {
            let body = r#"{"settings":{"number_of_replicas":0},"mappings":{"properties":{"n":{"type":"long"}}}}"#;
            ok("PUT", &format!("/{name}"), Some(body)).await;
        }
        let mut dest = dest.clone();
        dest["index"] = json!(to);
        let body = json!({"source": {"index": source}, "dest": dest, "script": {"source": script}});
        let answer = call("POST", "/_reindex?refresh=true", Some(&body.to_string())).await;
        let (left, moved) = (left(&to).await, left(&other).await);
        let answer = line(answer);
        answers.push(format!("{script} {dest}\n  {answer}\n  {left:?} {moved:?}"));
    }

    for index in [&source, &to, &other] {
        delete_index_quietly(index).await;
    }
    let answers = answers
        .join("\n")
        .replace(&to, "to")
        .replace(&other, "other");
    insta::assert_snapshot!("script_copies", answers.replace(&source, "source"));
}

#[tokio::test]
async fn the_script_of_a_copy_is_an_object() {
    let index = unique_name("scripted-none");
    let scripts = [r#""1""#, "5", "null", "{}", r#"{"source":"1","lang":"zz"}"#];

    let mut answers = Vec::new();
    for script in scripts {
        let body = format!(
            r#"{{"script":{script},"source":{{"index":"{index}"}},"dest":{{"index":"to"}}}}"#
        );
        answers.push(format!(
            "{script}\n  {}",
            line(call("POST", "/_reindex", Some(&body)).await)
        ));
    }

    insta::assert_snapshot!(
        "script_copies_refused",
        answers.join("\n").replace(&index, "index")
    );
}
