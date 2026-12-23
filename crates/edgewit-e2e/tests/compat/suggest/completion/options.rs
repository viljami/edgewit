//! What a completion suggestion refuses, and what its options show of their documents.

use serde_json::{Value, json};

use super::{index, starting, suggested, with};
use crate::{call::call, index::delete_index_quietly};

fn properties() -> Value {
    json!({
        "s": {"type": "completion"},
        "n": {"type": "integer"},
        "t": {"type": "text", "fields": {"s": {"type": "completion"}}},
    })
}

#[tokio::test]
async fn options_that_cannot_be() {
    let index = index(1, properties(), &[json!({"s": "nobel"})]).await;
    let of = |options: Value| starting("nob", &options);
    let shown = suggested(
        &index,
        vec![
            ("unknown", of(json!({"foo": 1}))),
            ("size 0", of(json!({"size": 0}))),
            ("size of letters", of(json!({"size": "x"}))),
            ("shard size 0", of(json!({"shard_size": 0}))),
            ("a number for the field", of(json!({"field": 5}))),
            ("a list for the field", of(json!({"field": ["s"]}))),
            ("no field", json!({"prefix": "nob", "completion": {}})),
            ("an empty field", of(json!({"field": ""}))),
            ("no text", with(json!({}), &json!({}))),
            ("another type", of(json!({"field": "t"}))),
            ("not mapped", of(json!({"field": "zz"}))),
            ("fuzzy of 5", of(json!({"fuzzy": 5}))),
            ("fuzzy unknown", of(json!({"fuzzy": {"foo": 1}}))),
            ("fuzzy min length", of(json!({"fuzzy": {"min_length": -1}}))),
            (
                "fuzzy prefix length",
                of(json!({"fuzzy": {"prefix_length": -1}})),
            ),
            ("fuzzy fuzziness", of(json!({"fuzzy": {"fuzziness": "x"}}))),
            (
                "fuzzy states",
                of(json!({"fuzzy": {"max_determinized_states": -1}})),
            ),
            (
                "many fuzzy states",
                of(json!({"fuzzy": {"max_determinized_states": 10_000_000}})),
            ),
            ("regex unknown", of(json!({"regex": {"foo": 1}}))),
            ("regex of true", of(json!({"regex": true}))),
            ("skip of 1", of(json!({"skip_duplicates": 1}))),
            ("contexts", of(json!({"contexts": {}}))),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn options_show_their_documents() {
    let docs = [
        json!({"s": "nobel prize", "n": 4, "t": "nobel text"}),
        json!({"s": {"input": ["nobody", "noble"], "weight": 3}, "n": 5}),
    ];
    let index = index(1, properties(), &docs).await;
    let suggest = json!({"s": {"prefix": "nob", "completion": {"field": "s"}}});
    let path = format!("/{index}/_search");
    let mut all = serde_json::Map::new();
    for (name, body) in [
        ("alone", json!({"suggest": suggest})),
        ("no source", json!({"suggest": suggest, "_source": false})),
        (
            "part of the source",
            json!({"suggest": suggest, "_source": ["n"]}),
        ),
        (
            "with hits",
            json!({"suggest": suggest, "query": {"term": {"n": 4}}, "size": 1}),
        ),
        (
            "no hits",
            json!({"suggest": suggest, "query": {"match_all": {}}, "size": 0}),
        ),
        (
            "more of the documents",
            json!({
                "suggest": suggest, "_source": false, "version": true, "seq_no_primary_term": true,
                "docvalue_fields": ["n"], "fields": ["s"], "query": {"match_none": {}},
            }),
        ),
        (
            "sorted",
            json!({"suggest": suggest, "_source": false, "sort": ["n"]}),
        ),
        (
            "from a text",
            json!({"_source": false, "suggest": {"s": {"prefix": "nob", "completion": {"field": "t.s"}}}}),
        ),
        (
            "with another suggester",
            json!({"_source": false, "suggest": {
                "text": "nobl", "a": {"term": {"field": "t"}}, "b": {"completion": {"field": "s"}},
            }}),
        ),
    ] {
        let (_, mut answer) = call("POST", &path, Some(&body.to_string())).await;
        let text = answer.to_string().replace(&index, "[index]");
        answer = serde_json::from_str(&text).unwrap();
        let shown = json!({"hits": answer["hits"], "suggest": answer["suggest"]});
        all.insert(name.to_owned(), shown);
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(all);
}
