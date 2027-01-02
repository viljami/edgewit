//! What `inner_hits` say of themselves: how they got their scores, and which version they are of.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/inner-hits/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    rescore::levels,
};

/// A question with objects in objects, and its two answers, the second written twice.
async fn documents() -> String {
    let index = unique_name("inner-hits");
    let inside = json!({"type": "nested", "properties": {"t": {"type": "text"}}});
    let object = json!({"type": "nested", "properties": {
        "t": {"type": "text"}, "n": {"type": "integer"}, "k": {"type": "keyword"}, "p": inside,
    }});
    let properties = json!({
        "t": {"type": "text"}, "o": object, "j": {"type": "join", "relations": {"question": "answer"}},
    });
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    put_index(&index, Some(&body)).await;
    let answer = json!({"name": "answer", "parent": "1"});
    // The replaced documents have no text: Lucene counts their words until it merges them away.
    let writes = [
        ("1", json!({})),
        (
            "1",
            json!({"t": "x", "j": "question", "o": [
                {"t": "a b", "n": 1, "k": "x", "p": [{"t": "z z"}, {"t": "z y"}]},
                {"t": "a c c", "n": 2, "k": "x"}, {"t": "a", "n": 3, "k": "y"},
            ]}),
        ),
        ("2", json!({"t": "a b", "j": answer})),
        ("3", json!({"j": answer})),
        ("3", json!({"t": "a a c", "j": answer})),
    ];
    let lines = writes.map(|(id, document)| {
        let action = json!({"index": {"_id": id, "routing": "1"}});
        format!("{action}\n{document}\n")
    });
    ok("POST", &format!("/{index}/_bulk"), Some(&lines.concat())).await;
    ok("POST", &format!("/{index}/_refresh"), None).await;
    index
}

/// The hit `hit`, and the inner hits in it.
fn shown(hit: &Value) -> Value {
    let mut all = Map::new();
    for name in [
        "_id",
        "_nested",
        "_version",
        "_seq_no",
        "_primary_term",
        "_score",
        "sort",
    ] {
        if let Some(value) = hit.get(name) {
            all.insert(name.to_owned(), value.clone());
        }
    }
    let names = ["_shard", "_node", "_explanation"].map(|name| hit.get(name).is_some());
    all.insert("says where".to_owned(), json!(names));
    if let Some(explanation) = hit.get("_explanation") {
        all.insert("explanation".to_owned(), levels(explanation));
    }
    if let Some(inner) = hit.get("inner_hits") {
        all.insert("inner".to_owned(), inner_hits(inner));
    }
    all.into()
}

fn inner_hits(groups: &Value) -> Value {
    let groups = groups.as_object().unwrap().iter();
    let groups = groups.map(|(name, group)| {
        let hits = group["hits"]["hits"].as_array().unwrap();
        (name.clone(), hits.iter().map(shown).collect())
    });
    Value::Object(groups.collect())
}

/// What the inner hits `options` of `query` show on `index`, or why they are refused.
async fn asked(index: &str, query: &Value, options: Value) -> Value {
    let mut query = query.clone();
    let inner = query.as_object_mut().unwrap().values_mut().next().unwrap();
    inner["inner_hits"] = options;
    let body = json!({"query": query}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    if status == 200 {
        let hits = answer["hits"]["hits"].as_array().unwrap();
        return hits
            .iter()
            .map(|hit| inner_hits(&hit["inner_hits"]))
            .collect();
    }
    let error = &answer["error"];
    let cause = &error["root_cause"][0];
    json!([
        status.as_u16(),
        error["reason"],
        cause["type"],
        cause["reason"],
        cause["line"],
        cause["col"]
    ])
}

fn objects(query: &Value) -> Value {
    json!({"nested": {"path": "o", "query": query}})
}

#[tokio::test]
async fn inner_hits_explain_their_scores() {
    let index = documents().await;
    let explain = json!({"explain": true});
    let a = json!({"match": {"o.t": "a"}});
    let several = json!({"bool": {
        "should": [{"match": {"o.t": "b"}}, {"match": {"o.t": "c"}}],
    }});
    let inside = json!({"nested": {
        "path": "o.p", "query": {"match": {"o.p.t": "z"}}, "inner_hits": {"explain": true},
    }});
    let mut all = Vec::new();
    for (query, options) in [
        (objects(&a), &explain),
        (
            objects(&a),
            &json!({"explain": "true", "sort": ["o.n"], "size": 1}),
        ),
        (objects(&several), &explain),
        (objects(&inside), &json!({})),
        (
            json!({"has_child": {"type": "answer", "query": {"match": {"t": "a"}}}}),
            &explain,
        ),
        (
            json!({"has_parent": {"parent_type": "question", "query": {"match": {"t": "x"}}}}),
            &explain,
        ),
    ] {
        all.push(asked(&index, &query, options.clone()).await);
    }
    assert_json_snapshot!("inner_hits_explained", all);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn inner_hits_show_their_versions() {
    let index = documents().await;
    let numbers = json!({"version": true, "seq_no_primary_term": true});
    let every = objects(&json!({"match_all": {}}));
    let answers = json!({"has_child": {"type": "answer", "query": {"match_all": {}}}});
    let mut all = Vec::new();
    for (query, options) in [
        (&every, json!({"version": true, "size": 1})),
        (&every, json!({"seq_no_primary_term": true})),
        (
            &every,
            json!({"seq_no_primary_term": "false", "explain": false, "version": "", "size": 1}),
        ),
        (&answers, numbers),
        // It is read, and changes nothing.
        (&every, json!({"collapse": {"field": "o.k"}})),
        (&answers, json!({"collapse": {"field": "no"}})),
        (&every, json!({"collapse": {}})),
        (&every, json!({"collapse": {"x": 1}})),
        (&every, json!({"collapse": {"field": 1}})),
        (
            &every,
            json!({"collapse": {"field": "o.k", "inner_hits": {}}}),
        ),
        (&every, json!({"collapse": "o.k"})),
        (&every, json!({"explain": 1})),
        (&every, json!({"explain": "x"})),
        (&every, json!({"version": null})),
        (&every, json!({"seq_no_primary_term": []})),
    ] {
        all.push(json!([
            options,
            asked(&index, query, options.clone()).await
        ]));
    }
    assert_json_snapshot!("inner_hits_versions", all);
    delete_index_quietly(&index).await;
}
