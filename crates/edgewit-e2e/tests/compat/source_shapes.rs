//! Every shape of `_source` in a search and in `_mget`, and of the body of `_mget`, as OpenSearch 3.10.1 takes them.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/multi-get/>

use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// The answers of `path` below a fresh index with one document to `bodies`: its `_source`, or the error.
async fn answers(path: &str, bodies: &[Value]) -> String {
    let name = unique_name("source-shapes");
    put_index(&name, None).await;
    let document = json!({"k": "a", "n": 1, "o": {"a": 1}}).to_string();
    let put = format!("/{name}/_doc/1?refresh=true");
    call("PUT", &put, Some(&document)).await;
    let mut lines = Vec::new();
    for body in bodies {
        let path = format!("/{name}/{path}");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let shown = if let Some(error) = answer.get("error") {
            format!("{status} {}", told(error))
        } else {
            let found = answer.pointer("/hits/hits/0").or(answer.pointer("/docs/0"));
            found
                .and_then(|hit| hit.get("_source"))
                .map_or("none".to_owned(), Value::to_string)
        };
        lines.push(format!("{body}\n  {shown}"));
    }
    delete_index_quietly(&name).await;
    lines.join("\n")
}

/// Those that both take.
fn sources() -> Vec<Value> {
    vec![
        json!({"includes": "k"}),
        json!({"include": "k"}),
        json!({"includes": ["k", "o"], "excludes": "o"}),
        json!({"exclude": ["k"]}),
        json!({"includes": []}),
        json!({}),
        json!([]),
        json!(["k"]),
        json!("k"),
        json!(true),
        json!(false),
        json!(1),
        json!(null),
    ]
}

#[tokio::test]
async fn of_a_search() {
    let mut bodies: Vec<Value> = sources();
    bodies.extend([
        json!({"bogus": 1}),
        json!({"bogus": ["k"]}),
        json!({"includes": 1}),
        json!({"includes": [1]}),
        json!({"includes": [null]}),
        json!({"includes": null}),
        json!({"excludes": [{}]}),
        json!({"includes": ["k"], "zz": true}),
        json!([["k"]]),
        json!("false"),
    ]);
    let bodies: Vec<Value> = bodies
        .iter()
        .map(|source| json!({ "_source": source }))
        .collect();
    insta::assert_snapshot!("of_a_search", answers("_search", &bodies).await);
}

#[tokio::test]
async fn of_a_document() {
    let mut bodies: Vec<Value> = sources();
    bodies.extend([
        json!({"includes": 1}),
        json!({"includes": {}}),
        json!({"includes": null}),
        json!({"includes": ["k"], "include": ["n"]}),
        json!([1]),
        json!("false"),
        json!("true"),
    ]);
    let bodies: Vec<Value> = bodies
        .iter()
        .map(|source| json!({"docs": [{"_id": "1", "_source": source}]}))
        .collect();
    insta::assert_snapshot!("of_a_document", answers("_mget", &bodies).await);
}

#[tokio::test]
async fn bodies_of_mget() {
    let bodies = [
        json!({"ids": ["1"], "zz": 1}),
        json!({"ids": ["1"], "zz": []}),
        json!({"ids": ["1"], "zz": {}}),
        json!({"docs": [{"_id": "1"}], "zz": null}),
        json!({"docs": [{"_id": "1"}], "ids": ["1"]}),
        json!({"ids": "1"}),
        json!({"ids": null}),
        json!({"ids": [1]}),
        json!({"ids": [null]}),
        json!({"ids": [["1"]]}),
        json!({"docs": "x"}),
        json!({"docs": {}}),
        json!({"docs": ["1"]}),
        json!({"docs": [{}]}),
        json!({"docs": [{"_id": "1"}, {"_id": null}]}),
        json!(["1"]),
    ];
    insta::assert_snapshot!("bodies_of_mget", answers("_mget", &bodies).await);
}
