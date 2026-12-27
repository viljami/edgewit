//! `_source` in the body of `_update` and in `_bulk`: the document that an update leaves, in its answer.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

async fn document(name: &str) -> Transcript {
    let mut t = Transcript::create(name, &json!({"settings": {"number_of_shards": 1}})).await;
    let document = json!({"a": 1, "b": {"c": 2, "d": 3}, "e": [{"f": 1, "g": 2}]}).to_string();
    t.setup("PUT", "/{index}/_doc/1", &document).await;
    t
}

/// What may be given, and what may not.
fn filters() -> Vec<Value> {
    vec![
        json!(true),
        json!(false),
        json!(null),
        json!("a"),
        json!("true"),
        json!(1),
        json!(["a", "e.f"]),
        json!([1]),
        json!({}),
        json!({"includes": ["b"], "excludes": ["b.c"]}),
        json!({"include": "a"}),
        json!({"x": 1}),
        json!({"includes": 1}),
        json!({"includes": ["a"], "excludes": ["a"]}),
    ]
}

#[tokio::test]
async fn an_update_shows_its_document() {
    let mut t = document("update-source").await;
    for filter in filters() {
        let body = json!({"_source": filter, "doc": {"n": 1}}).to_string();
        t.send("POST", "/{index}/_update/1", Some(&body)).await;
    }
    let upsert = json!({"_source": "q", "doc": {"a": 1}, "upsert": {"q": 1, "r": 2}});
    t.send("POST", "/{index}/_update/2", Some(&upsert.to_string()))
        .await;
    // The body's own counts.
    for url in ["_source=false", "_source=a", "_source_includes=b"] {
        for body in [
            r#"{"doc": {}}"#,
            r#"{"doc": {}, "_source": "e"}"#,
            r#"{"doc": {}, "_source": false}"#,
        ] {
            t.send("POST", &format!("/{{index}}/_update/1?{url}"), Some(body))
                .await;
        }
    }
    assert_json_snapshot!(t.finish().await);
}

/// The action line's `_source` counts first, then the one in the URL, then the body's.
#[tokio::test]
async fn an_item_of_a_bulk_shows_its_document() {
    let mut t = document("bulk-source").await;
    let path = "/{index}/_bulk?filter_path=items,error,status";
    let send = |action: &Value, body: &Value| format!("{action}\n{body}\n");
    for filter in filters() {
        let lines = [
            send(
                &json!({"update": {"_id": "1", "_source": filter}}),
                &json!({"doc": {"n": 1}}),
            ),
            send(
                &json!({"update": {"_id": "1"}}),
                &json!({"doc": {"n": 1}, "_source": filter}),
            ),
            send(
                &json!({"index": {"_id": "2", "_source": filter}}),
                &json!({"n": 1}),
            ),
        ];
        for lines in lines {
            t.send("POST", path, Some(&lines)).await;
        }
    }
    let both = json!({"doc": {"n": 1}, "_source": "a"});
    let twice = [
        send(&json!({"update": {"_id": "1", "_source": "b.c"}}), &both),
        // Each shows the document as it left it.
        send(&json!({"update": {"_id": "1"}}), &json!({"doc": {"n": 2}})),
        send(&json!({"update": {"_id": "1"}}), &json!({"doc": {"n": 3}})),
        send(
            &json!({"update": {"_id": "gone"}}),
            &json!({"doc": {"n": 3}}),
        ),
    ];
    t.send(
        "POST",
        "/{index}/_bulk?filter_path=items,error&_source=n",
        Some(&twice.concat()),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}
