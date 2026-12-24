//! `join`: which documents are the parents of which others, as OpenSearch 3.10.1 answers it (ADR 0232). `join_queries.rs` and
//! `join_aggregations.rs` have what finds and counts them.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/join/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

fn refusal(answer: &Value) -> Value {
    let error = &answer["error"];
    json!([
        error["type"],
        error["reason"],
        error["root_cause"][0]["type"],
        error["root_cause"][0]["reason"]
    ])
}

/// What `answer` shows under `path`, or why it is an error.
fn shown((status, answer): (StatusCode, Value), path: &str) -> Value {
    if status.is_success() {
        answer.pointer(path).cloned().unwrap_or_default()
    } else {
        refusal(&answer)
    }
}

fn relations() -> Value {
    json!({"question": ["answer", "note.short"], "answer": "vote"})
}

fn mappings() -> Value {
    json!({"properties": {
        "j": {"type": "join", "relations": relations()},
        "t": {"type": "text"},
        "n": {"type": "long"},
        "k": {"type": "keyword"},
    }})
}

fn child(name: &str, parent: &Value) -> Value {
    json!({"name": name, "parent": parent})
}

/// Four questions, five answers of which one is an orphan, a comment, two votes and a document without a relation.
pub async fn posts() -> String {
    let name = unique_name("join");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": mappings()});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let answer = |parent: Value| child("answer", &parent);
    let documents = [
        (
            "1",
            json!({"j": "question", "t": "how to bake bread", "n": 1, "k": "a"}),
        ),
        (
            "2",
            json!({"j": {"name": "question"}, "t": "how to cook rice", "n": 2, "k": "b"}),
        ),
        (
            "3",
            json!({"j": answer(json!("1")), "t": "use an oven", "n": 10, "k": "a"}),
        ),
        (
            "4",
            json!({"j": answer(json!("1")), "t": "use an oven and yeast", "n": 20, "k": "b"}),
        ),
        (
            "5",
            json!({"j": answer(json!(2)), "t": "boil water oven", "n": 30, "k": "b"}),
        ),
        (
            "6",
            json!({"j": child("note.short", &json!("1")), "t": "nice oven", "n": 5}),
        ),
        (
            "7",
            json!({"j": child("vote", &json!("3")), "n": 1, "k": "a"}),
        ),
        (
            "8",
            json!({"j": child("vote", &json!("3")), "n": 2, "k": "z"}),
        ),
        ("9", json!({"t": "no relation at all", "n": 7})),
        (
            "10",
            json!({"j": "question", "t": "bread without answers", "n": 3}),
        ),
        (
            "11",
            json!({"j": answer(json!("nobody")), "t": "oven orphan", "n": 40}),
        ),
        (
            "12",
            json!({"j": answer(json!("2")), "t": "rinse the rice", "n": 50, "k": "a"}),
        ),
    ];
    for (id, document) in documents {
        let path = format!("/{name}/_doc/{id}?routing=1&refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    name
}

/// Each of `bodies` with what a search of the index `name` answers.
pub async fn answers(name: &str, bodies: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for body in bodies {
        let path = format!("/{name}/_search?_source=false&size=20");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let said = if status == StatusCode::OK {
            let shown = json!([hits(&answer), answer["aggregations"]]).to_string();
            serde_json::from_str(&shown.replace(name, "{index}")).unwrap()
        } else {
            refusal(&answer)
        };
        out.push(json!([body, said]));
    }
    out
}

/// The hits, those with equal scores by id.
fn hits(answer: &Value) -> Value {
    let mut hits = answer["hits"]["hits"].as_array().unwrap().clone();
    let score = |hit: &Value| hit["_score"].as_f64().unwrap_or_default();
    if hits.iter().all(|hit| hit["sort"].is_null()) {
        hits.sort_by(|a, b| {
            let by_id = || a["_id"].as_str().cmp(&b["_id"].as_str());
            score(b).total_cmp(&score(a)).then_with(by_id)
        });
    }
    let mut shown = Vec::new();
    for mut hit in hits {
        let hit = hit.as_object_mut().unwrap();
        hit.remove("_index");
        hit.remove("_routing");
        shown.push(json!(hit));
    }
    shown.into()
}

/// What a new index makes of the field.
#[tokio::test]
async fn parameters() {
    let join = |more: Value| {
        let mut field = json!({"type": "join", "relations": relations()});
        for (name, value) in more.as_object().unwrap() {
            field[name] = value.clone();
        }
        json!({ "j": field })
    };
    let nested = json!({"properties": join(json!({}))});
    let cases = [
        json!({"j": {"type": "join"}}),
        join(json!({})),
        join(json!({"relations": {}})),
        join(json!({"relations": {"a": ["b"]}})),
        join(json!({"relations": {"a": 1}})),
        join(json!({"relations": {"a": []}})),
        join(json!({"relations": {"a": "a"}})),
        join(json!({"relations": {"a": "b", "b": "a"}})),
        join(json!({"relations": {"a": "c", "b": "c"}})),
        join(json!({"relations": ["a"]})),
        join(json!({"relations": "a"})),
        join(json!({"relations": null})),
        join(json!({"eager_global_ordinals": false})),
        join(json!({"eager_global_ordinals": "x"})),
        join(json!({"index": true})),
        join(json!({"store": true})),
        join(json!({"doc_values": true})),
        join(json!({"meta": {"a": "b"}})),
        join(json!({"copy_to": "x"})),
        join(json!({"boost": 1})),
        json!({"j": join(json!({}))["j"], "i": join(json!({}))["j"]}),
        json!({"o": nested}),
        json!({"t": {"type": "text", "fields": join(json!({}))}}),
    ];
    let mut out = Vec::new();
    for properties in cases {
        let name = unique_name("join-parameters");
        let body = json!({"mappings": {"properties": properties}});
        let created = call("PUT", &format!("/{name}"), Some(&body.to_string())).await;
        let said = if created.0.is_success() {
            let mapping = call("GET", &format!("/{name}/_mapping"), None).await;
            shown(mapping, &format!("/{name}/mappings/properties"))
        } else {
            refusal(&created.1)
        };
        out.push(json!([properties, said]));
        delete_index_quietly(&name).await;
    }
    assert_json_snapshot!(out);
}

#[tokio::test]
async fn updates_of_the_mapping() {
    let name = unique_name("join-updates");
    let body = json!({"mappings": mappings()});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let path = format!("/{name}/_mapping");
    let of = |relations: Value| json!({"j": {"type": "join", "relations": relations}});
    let mut out = Vec::new();
    for properties in [
        of(relations()),
        of(json!({"question": ["answer", "note.short", "like"], "answer": "vote"})),
        of(json!({"question": ["answer"], "answer": "vote"})),
        of(json!({"question": ["answer", "note.short", "like"]})),
        of(
            json!({"question": ["answer", "note.short", "like"], "answer": ["vote"], "page": "note"}),
        ),
        of(
            json!({"question": ["answer", "note.short", "like"], "answer": ["vote"], "page": ["note", "question"]}),
        ),
        of(
            json!({"question": ["answer", "note.short", "like"], "answer": ["vote"], "page": "note", "like": "x"}),
        ),
        json!({"j": {"type": "keyword"}}),
        json!({"other": of(relations())["j"]}),
    ] {
        let body = json!({ "properties": properties }).to_string();
        let answer = call("PUT", &path, Some(&body)).await;
        let mapping = call("GET", &path, None).await;
        out.push(json!([
            properties,
            shown(answer, "/acknowledged"),
            shown(mapping, &format!("/{name}/mappings/properties/j"))
        ]));
    }
    assert_json_snapshot!(out);
    delete_index_quietly(&name).await;
}

/// Which values a document may have, and whether it needs a routing.
#[tokio::test]
async fn documents() {
    let name = posts().await;
    let mut out = Vec::new();
    let answer = |parent: Value| child("answer", &parent);
    for (routing, value) in [
        ("", json!("question")),
        ("", json!({"name": "question", "parent": "1"})),
        ("", answer(json!("1"))),
        ("?routing=1", json!("answer")),
        ("?routing=1", json!({"name": "answer"})),
        ("?routing=1", answer(json!(null))),
        ("?routing=1", answer(json!(""))),
        ("?routing=1", answer(json!(1.5))),
        ("?routing=1", answer(json!(true))),
        ("?routing=1", answer(json!(["1"]))),
        ("?routing=1", answer(json!({"x": 1}))),
        ("", json!("other")),
        ("", json!({"parent": "1"})),
        ("", json!({"name": "question", "id": "1"})),
        ("", json!({"name": 1})),
        ("", json!({"name": null})),
        ("", json!({})),
        ("", json!(1)),
        ("", json!(true)),
        ("", json!(null)),
        ("", json!([])),
        ("", json!(["question"])),
    ] {
        let path = format!("/{name}/_doc/new{routing}");
        let body = json!({ "j": value }).to_string();
        let answer = call("PUT", &path, Some(&body)).await;
        out.push(json!([routing, value, shown(answer, "/result")]));
        call("DELETE", &path, None).await;
    }
    assert_json_snapshot!(out);
    delete_index_quietly(&name).await;
}

/// An update keeps the routing of the document, which a child needs.
#[tokio::test]
async fn updated_children() {
    let name = posts().await;
    let mut out = Vec::new();
    for (path, body) in [
        ("_update/3", json!({"doc": {"n": 11}})),
        ("_update/3?routing=1", json!({"doc": {"n": 12}})),
        ("_update/3", json!({"doc": {"j": {"parent": "2"}}})),
        ("_update/3", json!({"doc": {"j": {"name": "other"}}})),
        (
            "_update/new",
            json!({"doc": {"j": child("answer", &json!("1"))}, "doc_as_upsert": true}),
        ),
        (
            "_update/new?routing=1",
            json!({"doc": {"j": child("answer", &json!("1"))}, "doc_as_upsert": true}),
        ),
    ] {
        let sent = call("POST", &format!("/{name}/{path}"), Some(&body.to_string())).await;
        out.push(json!([path, body, shown(sent, "/result")]));
    }
    let actions = format!(
        "{}\n{}\n{}\n{}\n",
        json!({"update": {"_id": "4"}}),
        json!({"doc": {"n": 21}}),
        json!({"index": {"_id": "5"}}),
        json!({"j": child("answer", &json!("1"))}),
    );
    let (_, bulk) = call("POST", &format!("/{name}/_bulk"), Some(&actions)).await;
    out.push(json!([
        bulk["items"][0]["update"]["status"],
        refusal(&bulk["items"][1]["index"])
    ]));
    for id in ["3", "4", "5", "new"] {
        let document = ok("GET", &format!("/{name}/_doc/{id}?routing=1"), None).await;
        out.push(json!([id, document["_routing"], document["_source"]]));
    }
    assert_json_snapshot!(out);
    delete_index_quietly(&name).await;
}

/// What names the fields that the mapping does not show.
#[tokio::test]
async fn hidden_fields() {
    let name = posts().await;
    let fields = ok("GET", &format!("/{name}/_mapping/field/j*,_parent*"), None).await;
    let caps = ok(
        "GET",
        &format!("/{name}/_field_caps?fields=j*,_parent*,_feature"),
        None,
    )
    .await;
    let without = unique_name("join-none");
    assert_eq!(
        put_index(&without, Some(&json!({}))).await.status(),
        StatusCode::OK
    );
    let others = ok(
        "GET",
        &format!("/{without}/_field_caps?fields=_parent*,_feature"),
        None,
    )
    .await;
    assert_json_snapshot!([
        &fields[&name]["mappings"],
        &caps["fields"],
        &others["fields"]
    ]);
    delete_index_quietly(&name).await;
    delete_index_quietly(&without).await;
}

/// A dynamic template may give the type, and any other that is an option of the field.
#[tokio::test]
async fn templates() {
    let mut out = Vec::new();
    for mapping in [
        json!({"type": "join", "relations": {"question": "answer"}}),
        json!({"type": "token_count", "analyzer": "standard"}),
        json!({"type": "constant_keyword", "value": "question"}),
    ] {
        let name = unique_name("join-templates");
        let template = json!({"t": {"match": "j", "mapping": mapping}});
        let body = json!({"mappings": {"dynamic_templates": [template]}});
        assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
        let document = json!({"j": "question"}).to_string();
        let sent = call("PUT", &format!("/{name}/_doc/1"), Some(&document)).await;
        let shown_as = call("GET", &format!("/{name}/_mapping"), None).await;
        out.push(json!([
            shown(sent, "/result"),
            shown(shown_as, &format!("/{name}/mappings/properties"))
        ]));
        delete_index_quietly(&name).await;
    }
    assert_json_snapshot!(out);
}
