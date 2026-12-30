//! `_scripts/painless/_execute` and `_scripts/painless/_context`, and Painless scripts that are stored, as OpenSearch 3.10.1
//! answers them. ADR 0486 has what they answer otherwise.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/exec-script/>

use serde_json::json;

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_updates::{index, line},
};

#[tokio::test]
async fn a_script_is_tried_out() {
    let scripts = [
        json!({"script": {"source": "params.a / params.b", "params": {"a": 6, "b": 4.0}}}),
        json!({"script": {"source": "[1, 'a', null, ['k': true]]"}, "context": "painless_test"}),
        json!({"script": {"source": "int f(int n) { n < 2 ? n : f(n - 1) + f(n - 2) } f(20)"}}),
        json!({"script": {"source": "def s = 0; for (int i = 0; i < 5; ++i) { s += i } s"}}),
        json!({"script": {"source": "Math. PI"}}),
        json!({"script": {"source": "params.x.y"}}),
        json!({"script": {"source": "int x = 'a'"}}),
        json!({"script": {"source": ""}}),
        json!({"script": {"source": "1 / 0"}}),
        json!({"script": {"source": "while (true) {}"}}),
        json!({"script": "1"}),
        json!({"script": {}}),
        json!({"script": {"id": "no-such-script"}}),
        json!({"script": {"source": "1", "lang": "zz"}}),
        json!({"script": {"source": "1", "lang": "mustache"}}),
        json!({"script": {"source": "1"}, "context": "zz"}),
        json!({"script": {"source": "1"}, "context": 5}),
        json!({"script": {"source": "1"}, "context_setup": {"zz": 1}}),
        json!({"script": {"source": "1"}, "zz": 1}),
        json!({}),
        json!([1]),
    ];

    let mut answers = Vec::new();
    for body in &scripts {
        let answer = call(
            "POST",
            "/_scripts/painless/_execute",
            Some(&body.to_string()),
        )
        .await;
        answers.push(format!("{body}\n  {}", line(answer)));
    }
    let read = call(
        "GET",
        "/_scripts/painless/_execute",
        Some(r#"{"script":{"source":"1 + 1"}}"#),
    )
    .await;
    answers.push(format!("GET {}", line(read)));
    let nothing = call("POST", "/_scripts/painless/_execute", None).await;
    answers.push(format!("nothing {}", line(nothing)));

    insta::assert_snapshot!("script_execute", answers.join("\n"));
}

/// The classes and the methods that a script may use, which OpenSearch lists in any order.
#[tokio::test]
async fn the_classes_of_a_context_are_listed() {
    let shown = ok(
        "GET",
        "/_scripts/painless/_context?context=painless_test",
        None,
    )
    .await;
    let unknown = call("GET", "/_scripts/painless/_context?context=zz", None).await;

    assert_eq!(shown["name"], "painless_test");
    let classes = shown["classes"].as_array().unwrap();
    let class = |name: &str| classes.iter().find(|class| class["name"] == name).unwrap();
    let list = class("java.util.List");
    let methods = list["methods"].as_array().unwrap();
    let sorted = json!({"declaring": "java.util.List", "name": "sort", "return": "void", "parameters": ["java.util.Comparator"]});
    assert!(methods.contains(&sorted), "{list}");
    assert_eq!(list["imported"], true);
    assert_eq!(list["constructors"], json!([]));
    let constants = &class("java.lang.Math")["static_fields"];
    assert_eq!(constants.as_array().map(Vec::len), Some(2), "{constants}");
    insta::assert_snapshot!("script_context", line(unknown));
}

#[tokio::test]
async fn a_painless_script_is_stored_and_run() {
    let index = index("scripted-stored").await;
    let id = unique_name("adds");
    let path = format!("/_scripts/{id}");
    // OpenSearch keeps scripts by their text, with the name under which it first saw each: the text is another one in each run.
    // It is as long in each run too, since errors count its letters.
    let run = format!("{id:_<60}");
    let source =
        format!("ctx._source.n += params.by /* added to what is there already, by {run} */");
    let adds = json!({"script": {"lang": "painless", "source": source}});
    let broken = json!({"script": {"lang": "painless", "source": "ctx._source.n +"}});
    let nothing = json!({"script": {"lang": "painless", "source": ""}});

    let mut answers = Vec::new();
    for (path, body) in [
        (path.clone(), &nothing),
        (format!("{path}/update"), &broken),
        (format!("{path}/zz"), &adds),
        (format!("{path}/update"), &adds),
    ] {
        answers.push(line(call("PUT", &path, Some(&body.to_string())).await));
    }
    answers.push(line(call("GET", &path, None).await));
    for params in [json!({"by": 5}), json!({"by": []})] {
        let body = json!({"script": {"id": id, "params": params}});
        let answer = call(
            "POST",
            &format!("/{index}/_update/1"),
            Some(&body.to_string()),
        )
        .await;
        answers.push(line(answer));
    }
    let left = ok("GET", &format!("/{index}/_doc/1"), None).await;
    answers.push(left["_source"].to_string());

    call("DELETE", &path, None).await;
    delete_index_quietly(&index).await;
    let answers = answers
        .join("\n")
        .replace(&index, "index")
        .replace(&run, "adds")
        .replace(&id, "adds");
    insta::assert_snapshot!("script_stored", answers);
}
