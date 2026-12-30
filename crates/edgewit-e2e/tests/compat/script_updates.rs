//! Painless scripts in `_update` and `_bulk`, as OpenSearch 3.10.1 runs them. ADR 0486 has what they answer otherwise.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with the documents 1 to 3, `n` their id, the third with a routing of its own.
pub async fn index(prefix: &str) -> String {
    let index = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_replicas": 0, "number_of_shards": 1},
        "mappings": {"properties": {"n": {"type": "long"}, "t": {"type": "keyword"}}},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    documents(&index).await;
    index
}

/// Writes the documents of [`index`] as they were at first.
pub async fn documents(index: &str) {
    let routed = [("1", ""), ("2", ""), ("3", "&routing=r3")];
    for (id, routing) in routed {
        let path = format!("/{index}/_doc/{id}?refresh=true{routing}");
        let body = format!(r#"{{"n":{id},"t":["a"]}}"#);
        let (status, answer) = call("PUT", &path, Some(&body)).await;
        assert!(status.is_success(), "{answer}");
    }
}

/// `value` without what differs from one run or one server to the next.
fn steady(value: &mut Value) {
    const LEFT_OUT: [&str; 6] = [
        "took",
        "_seq_no",
        "_primary_term",
        "_shards",
        "root_cause",
        "index_uuid",
    ];
    match value {
        Value::Object(fields) => {
            fields.retain(|name, value| {
                let is_nameless = name == "caused_by" && value["reason"].is_null();
                !LEFT_OUT.contains(&name.as_str()) && !is_nameless
            });
            if let Some(Value::Array(stack)) = fields.get_mut("script_stack") {
                let is_of_java =
                    |line: &str| line.starts_with("java.") || line.starts_with("org.opensearch.");
                stack.retain(|line| !line.as_str().is_some_and(is_of_java));
            }
            fields.values_mut().for_each(steady);
        }
        Value::Array(items) => items.iter_mut().for_each(steady),
        _ => {}
    }
}

/// An answer on one line.
pub fn line((status, mut answer): (StatusCode, Value)) -> String {
    steady(&mut answer);
    format!("{} {answer}", status.as_u16())
}

fn script(source: &str) -> Value {
    json!({"script": source})
}

/// Updates of the document 1, one after the other: each finds what the one before left.
fn updates() -> Vec<Value> {
    let by =
        json!({"source": "ctx._source.n += params.by", "params": {"by": 4}, "lang": "painless"});
    let all = "ctx._source.all = ctx.keySet().stream().sorted().collect(Collectors.toList()); \
        ctx._source.seen = ['' + ctx._version, ctx.op, ctx._id, ctx._routing, '' + (ctx._now > 1600000000000L)]";
    vec![
        json!({"script": by}),
        script("ctx._source.t.add('b'); ctx._source.o = ['k': [1, null, 2]]"),
        script("ctx._source.remove('o')"),
        script("ctx._source.t = ctx._source.t"),
        script(all),
        script(
            "ctx._id = '7'; ctx._version = 99; ctx._routing = 'q'; ctx.other = 1; ctx._source.n = 7",
        ),
        script("ctx.op = 'none'"),
        script("ctx.op = 'zz'"),
        script("ctx.op = null"),
        script("ctx.op = 5"),
        script("ctx._source = null"),
        script("ctx._source = 'a'"),
        script("ctx._source.n = 'abc'"),
        script("ctx._source.zz.y = 1"),
        script("ctx._source.zz +"),
        script("params.a = 1"),
        script("throw new IllegalArgumentException('no')"),
        script("ctx._source.v = Optional.of(1)"),
        script("ctx._source.v = ctx._source"),
        script(""),
        json!({"script": 5}),
        json!({"script": {}}),
        json!({"script": {"source": "1", "lang": "zz"}}),
        json!({"script": {"id": "no-such-script"}}),
        json!({"script": {"id": "no-such-script", "lang": "painless"}}),
        json!({"script": {"id": "a", "source": "1"}}),
        json!({"script": {"source": "1", "other": 1}}),
        json!({"script": {"source": "1", "params": 5}}),
        json!({"script": {"source": "1", "options": {"a": "b"}}}),
        json!({"script": "1", "doc": {"n": 2}}),
        json!({"script": "1", "doc_as_upsert": true}),
        json!({"script": "ctx._source.n = 3", "_source": ["n"]}),
        json!({"script": "ctx.op = 'none'", "_source": true}),
        json!({"script": "ctx.op = 'delete'", "_source": true}),
        script("ctx.op = 'none'"),
    ]
}

#[tokio::test]
async fn a_script_updates_a_document() {
    let index = index("scripted").await;

    let mut answers = Vec::new();
    for body in updates() {
        let answer = call(
            "POST",
            &format!("/{index}/_update/1"),
            Some(&body.to_string()),
        )
        .await;
        let left = call("GET", &format!("/{index}/_doc/1"), None).await.1;
        let left = &left["_source"];
        answers.push(format!("{body}\n  {}\n  {left}", line(answer)));
    }

    delete_index_quietly(&index).await;
    let answers = answers.join("\n").replace(&index, "index");
    insta::assert_snapshot!("script_updates", answers);
}

#[tokio::test]
async fn a_script_makes_a_missing_document() {
    let index = index("scripted-upsert").await;
    let made = "ctx._source.n = 9";
    let bodies = [
        json!({"script": made, "upsert": {"n": 5}}),
        json!({"script": made, "upsert": {"n": 5}, "scripted_upsert": true}),
        json!({"script": made, "upsert": {}, "scripted_upsert": true}),
        json!({"script": "ctx.op = 'none'", "upsert": {"n": 5}, "scripted_upsert": true}),
        json!({"script": "ctx.op = 'delete'", "upsert": {"n": 5}, "scripted_upsert": true}),
        json!({"script": "ctx._source.op = ctx.op; ctx._source.k = ctx.size()", "upsert": {}, "scripted_upsert": true}),
        json!({"script": made, "scripted_upsert": true}),
        json!({"script": made}),
    ];

    let mut answers = Vec::new();
    for (at, body) in bodies.iter().enumerate() {
        let path = format!("/{index}/_update/new-{at}");
        let answer = call("POST", &path, Some(&body.to_string())).await;
        let left = call("GET", &format!("/{index}/_doc/new-{at}"), None)
            .await
            .1;
        answers.push(format!("{body}\n  {}\n  {}", line(answer), left["_source"]));
    }

    delete_index_quietly(&index).await;
    let answers = answers.join("\n").replace(&index, "index");
    insta::assert_snapshot!("script_upserts", answers);
}

#[tokio::test]
async fn the_items_of_a_bulk_run_scripts() {
    let index = index("scripted-bulk").await;
    let items = [
        ("1", json!({"script": "ctx._source.n = 9"})),
        (
            "1",
            json!({"script": "ctx._source.fresh = ctx._source.n + 1"}),
        ),
        ("2", json!({"script": "ctx.op = 'delete'"})),
        ("2", json!({"script": "ctx.op = 'delete'"})),
        (
            "4",
            json!({"script": "ctx._source.other = 'a b'", "upsert": {"n": 4}, "scripted_upsert": true}),
        ),
        ("4", json!({"script": "ctx.op = 'none'"})),
        (
            "5",
            json!({"script": "ctx.op = 'none'", "upsert": {}, "scripted_upsert": true}),
        ),
        ("1", json!({"script": "ctx._source.zz.y = 1"})),
        ("1", json!({"script": {"id": "no-such-script"}})),
        ("1", json!({"script": "ctx.op = 'none'", "_source": true})),
    ];
    let lines = items.iter().map(|(id, body)| {
        let action = json!({"update": {"_id": id}});
        [action.to_string(), body.to_string()]
    });
    let lines: Vec<String> = lines.flatten().collect();
    let body = lines.join("\n") + "\n";

    let answer = ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&body)).await;
    let found = ok("GET", &format!("/{index}/_search?sort=n"), None).await;

    delete_index_quietly(&index).await;
    let items = answer["items"].as_array().unwrap();
    let mut lines: Vec<String> = items
        .iter()
        .map(|item| line((StatusCode::OK, item["update"].clone())))
        .collect();
    let hits = found["hits"]["hits"].as_array().unwrap();
    lines.extend(
        hits.iter()
            .map(|hit| format!("{} {}", hit["_id"], hit["_source"])),
    );
    let lines = lines.join("\n").replace(&index, "index");
    insta::assert_snapshot!("script_bulk", lines);
}
