//! `parent_id`, `has_child` and `has_parent` as OpenSearch 3.10.1 answers them (ADR 0232), on the index of `join.rs`.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/index/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::delete_index_quietly,
    join::{answers, posts},
};

async fn queries(name: &str, queries: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let bodies = queries.into_iter().map(|query| json!({ "query": query }));
    answers(name, bodies).await
}

fn oven() -> Value {
    json!({"match": {"t": "oven"}})
}

fn every() -> Value {
    json!({"match_all": {}})
}

/// The query `kind` with `body` and the parameters `more`.
fn with(kind: &str, mut body: Value, more: &Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    json!({ kind: body })
}

fn has_child(name: &str, query: &Value, more: &Value) -> Value {
    with("has_child", json!({"type": name, "query": query}), more)
}

fn has_parent(name: &str, query: &Value, more: &Value) -> Value {
    with(
        "has_parent",
        json!({"parent_type": name, "query": query}),
        more,
    )
}

#[tokio::test]
async fn by_the_id_of_the_parent() {
    let name = posts().await;
    let asked = [
        json!({"type": "answer", "id": "1"}),
        json!({"type": "answer", "id": 1}),
        json!({"type": "answer", "id": "2", "boost": 3}),
        json!({"type": "answer", "id": "10"}),
        json!({"type": "note.short", "id": "1"}),
        json!({"type": "vote", "id": "3"}),
        json!({"type": "question", "id": "1"}),
        json!({"type": "other", "id": "1"}),
        json!({"type": "other", "id": "1", "ignore_unmapped": true}),
        json!({"id": "1"}),
        json!({"type": "answer", "id": "1", "x": 1}),
    ];
    let asked = asked.map(|body| json!({ "parent_id": body }));
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn parents_by_their_children() {
    let name = posts().await;
    let none = json!({});
    let number = json!({"function_score": {"field_value_factor": {"field": "n"}}});
    let mut asked = Vec::new();
    for kind in ["answer", "note.short", "vote", "question", "other"] {
        asked.push(has_child(kind, &every(), &none));
    }
    for mode in ["none", "min", "max", "sum", "avg", "other"] {
        asked.push(has_child("answer", &oven(), &json!({"score_mode": mode})));
        asked.push(has_child("answer", &number, &json!({"score_mode": mode})));
    }
    for more in [
        json!({"min_children": 2}),
        json!({"max_children": 1}),
        json!({"min_children": 0}),
        json!({"min_children": 0, "max_children": 0}),
        json!({"min_children": 3, "max_children": 2}),
        json!({"min_children": -1}),
        json!({"max_children": -1}),
        json!({"min_children": 2, "score_mode": "sum"}),
        json!({"boost": 2}),
        json!({"boost": 2, "score_mode": "max"}),
        json!({"_name": "x"}),
        json!({"ignore_unmapped": true}),
        json!({"other": 1}),
    ] {
        asked.push(has_child("answer", &every(), &more));
    }
    asked.push(has_child(
        "other",
        &every(),
        &json!({"ignore_unmapped": true}),
    ));
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn children_by_their_parent() {
    let name = posts().await;
    let bread = json!({"match": {"t": "bread oven"}});
    let mut asked = Vec::new();
    for kind in ["question", "answer", "vote", "other"] {
        asked.push(has_parent(kind, &every(), &json!({})));
        asked.push(has_parent(kind, &bread, &json!({"score": true})));
    }
    for more in [
        json!({"boost": 2}),
        json!({"boost": 2, "score": true}),
        json!({"score": "x"}),
        json!({"_name": "x"}),
        json!({"other": 1}),
    ] {
        asked.push(has_parent("question", &bread, &more));
    }
    asked.push(has_parent(
        "other",
        &every(),
        &json!({"ignore_unmapped": true}),
    ));
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn incomplete() {
    let name = posts().await;
    let asked = [
        json!({"has_child": {}}),
        json!({"has_child": {"query": every()}}),
        json!({"has_child": {"type": "answer"}}),
        json!({"has_child": {"type": "answer", "query": {}}}),
        json!({"has_child": {"type": "answer", "query": every(), "score_mode": 3}}),
        json!({"has_parent": {}}),
        json!({"has_parent": {"query": every()}}),
        json!({"has_parent": {"parent_type": "question"}}),
        json!({"has_parent": {"type": "question", "query": every()}}),
    ];
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn beside_and_inside_other_queries() {
    let name = posts().await;
    let none = json!({});
    let bread = json!({"match": {"t": "bread"}});
    let many = json!({"range": {"n": {"gte": 15}}});
    let named = json!({"term": {"k": {"value": "a", "_name": "inside"}}});
    let asked = [
        has_child(
            "answer",
            &has_child("vote", &json!({"term": {"k": "a"}}), &none),
            &none,
        ),
        has_parent("answer", &has_parent("question", &bread, &none), &none),
        has_child("answer", &has_parent("question", &bread, &none), &none),
        json!({"bool": {"must": [bread], "filter": [has_child("answer", &many, &none)]}}),
        json!({"bool": {"must": [bread], "must_not": [has_child("answer", &every(), &none)]}}),
        json!({"bool": {"must": [every()], "should": [has_child("answer", &oven(), &json!({"score_mode": "sum"}))]}}),
        json!({"constant_score": {"filter": has_parent("question", &every(), &none), "boost": 3}}),
        json!({"bool": {"should": [has_child("answer", &named, &json!({"_name": "outside"})), every()]}}),
    ];
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn inner_hits() {
    let name = posts().await;
    let mut asked = Vec::new();
    for hits in [
        json!({}),
        json!({"size": 1, "sort": [{"n": "desc"}], "_source": false, "name": "best", "docvalue_fields": ["k"]}),
        json!({"from": 1, "_source": ["n"], "highlight": {"fields": {"t": {}}}}),
    ] {
        asked.push(has_child(
            "answer",
            &oven(),
            &json!({"inner_hits": hits, "score_mode": "max"}),
        ));
        asked.push(has_parent(
            "question",
            &every(),
            &json!({"inner_hits": hits}),
        ));
    }
    let votes = has_child(
        "vote",
        &every(),
        &json!({"inner_hits": {"_source": ["k"], "sort": ["n"]}}),
    );
    asked.push(has_child(
        "answer",
        &votes,
        &json!({"inner_hits": {"_source": false}}),
    ));
    assert_json_snapshot!(queries(&name, asked).await);
    delete_index_quietly(&name).await;
}

/// Queries, sorts and values of the field itself, and of the hidden ones.
#[tokio::test]
async fn as_a_field() {
    let name = posts().await;
    let mut asked = Vec::new();
    for query in [
        json!({"term": {"j": "question"}}),
        json!({"term": {"j": {"value": "answer", "boost": 2}}}),
        json!({"terms": {"j": ["question", "note.short"]}}),
        json!({"match": {"j": "question"}}),
        json!({"exists": {"field": "j"}}),
        json!({"exists": {"field": "j#question"}}),
        json!({"term": {"j#question": "1"}}),
        json!({"term": {"j#answer": "3"}}),
        json!({"prefix": {"j": "a"}}),
        json!({"wildcard": {"j": "*"}}),
        json!({"range": {"j": {"gte": "b"}}}),
        json!({"query_string": {"query": "question"}}),
        json!({"regexp": {"j": "q.*"}}),
        json!({"fuzzy": {"j": "answer"}}),
        json!({"match_phrase": {"j": "question"}}),
    ] {
        asked.push(json!({ "query": query }));
    }
    for more in [
        json!({"sort": ["j", "n"]}),
        json!({"sort": ["j#question", "n"]}),
        json!({"docvalue_fields": ["j", "j#question", "j#answer"]}),
        json!({"fields": ["j", "n"]}),
        json!({"fields": ["j#question"]}),
        json!({"collapse": {"field": "j"}}),
        json!({"collapse": {"field": "j#question"}}),
    ] {
        asked.push(more);
    }
    assert_json_snapshot!(answers(&name, asked).await);
    delete_index_quietly(&name).await;
}

/// The id that parents and children share. OpenSearch explains a child as a match of `has_child` too, when its parent is one:
/// Edgewit does not.
#[tokio::test]
async fn explained() {
    let name = posts().await;
    let mut out = Vec::new();
    let sum = json!({"score_mode": "sum"});
    let cases = [
        ("1", has_child("answer", &oven(), &sum)),
        ("10", has_child("answer", &oven(), &sum)),
        ("9", has_child("answer", &oven(), &sum)),
        (
            "3",
            has_parent(
                "question",
                &json!({"match": {"t": "bread"}}),
                &json!({"score": true}),
            ),
        ),
        (
            "5",
            has_parent("question", &json!({"match": {"t": "bread"}}), &json!({})),
        ),
    ];
    for (id, query) in cases {
        let body = json!({ "query": query }).to_string();
        let path = format!("/{name}/_explain/{id}?routing=1");
        let answer = ok("POST", &path, Some(&body)).await;
        let path = format!("/{name}/_validate/query?explain=true");
        let written = ok("POST", &path, Some(&body)).await;
        let written = &written["explanations"][0]["explanation"];
        out.push(json!([
            id,
            query,
            answer["matched"],
            answer["explanation"],
            written
        ]));
    }
    assert_json_snapshot!(out);
    delete_index_quietly(&name).await;
}

/// By query too, where a child keeps its routing.
#[tokio::test]
async fn updates_and_deletes_by_query() {
    let name = posts().await;
    let first = json!({"query": has_parent("question", &json!({"term": {"n": 1}}), &json!({}))});
    let second = json!({"query": has_child("answer", &json!({"term": {"n": 30}}), &json!({}))});
    let mut out = Vec::new();
    for (path, body) in [
        ("_update_by_query", &first),
        ("_delete_by_query", &second),
        ("_count", &first),
    ] {
        let path = format!(
            "/{name}/{path}{}",
            if path == "_count" {
                ""
            } else {
                "?refresh=true"
            }
        );
        let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
        out.push(json!([
            answer["total"],
            answer["updated"],
            answer["deleted"],
            answer["count"]
        ]));
    }
    let every = json!({"sort": ["_id"], "_source": false, "size": 20}).to_string();
    let left = ok("POST", &format!("/{name}/_search"), Some(&every)).await;
    let left = left["hits"]["hits"].as_array().unwrap();
    out.extend(left.iter().map(|hit| json!([hit["_id"], hit["_routing"]])));
    assert_json_snapshot!(out);
    delete_index_quietly(&name).await;
}
