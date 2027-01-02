//! `collate` of a `phrase` suggester: which suggestions a query finds a document with (ADR 0230).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/#checking-suggestions-against-a-query>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{call::ok, index::unique_name, transcript::Transcript};

/// What the suggester with each `collate` suggests for `nobl prise`.
async fn suggested(name: &str, collates: &[Value]) -> Value {
    let mut t = Transcript::create(
        name,
        &json!({
            "settings": {"number_of_shards": 1},
            "mappings": {"properties": {"t": {"type": "text"}, "n": {"type": "long"}}},
        }),
    )
    .await;
    let texts = [
        "nobel prize winner",
        "noble prize money",
        "nobel prize speech",
        "noble metals",
        "the price of money",
        "nobel price",
        "a prize for peace",
    ];
    for (n, text) in texts.iter().enumerate() {
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &json!({"t": text, "n": n}).to_string())
            .await;
    }
    for collate in collates {
        let phrase = json!({
            "field": "t", "size": 5, "max_errors": 2, "confidence": 0,
            "direct_generator": [{"field": "t", "suggest_mode": "always", "min_word_length": 1}],
            "highlight": {"pre_tag": "<", "post_tag": ">"},
            "collate": collate,
        });
        let body = json!({"size": 0, "suggest": {"s": {"text": "nobl prise", "phrase": phrase}}});
        let path =
            "/{index}/_search?filter_path=suggest,error.root_cause.type,error.root_cause.reason";
        t.send("POST", path, Some(&body.to_string())).await;
    }
    t.finish().await
}

#[tokio::test]
async fn suggestions_that_find_a_document() {
    let phrase = json!({"source": {"match_phrase": {"t": "{{suggestion}}"}}});
    let any_field =
        json!({"source": {"match": {"{{field}}": {"query": "{{suggestion}}", "operator": "and"}}}});
    let first = json!({"source": {"bool": {
        "must": {"match_phrase": {"t": "{{suggestion}}"}},
        "filter": {"range": {"n": {"lt": 1}}},
    }}});
    let collates = [
        json!({}),
        json!({"query": phrase}),
        json!({"query": phrase, "prune": true}),
        json!({"query": any_field, "params": {"field": "t"}, "prune": "true"}),
        json!({"query": first}),
        json!({"query": "{\"match_none\": {}}"}),
        json!({"query": {"source": {"match": {"unmapped": "{{suggestion}}"}}}, "prune": true}),
    ];
    assert_json_snapshot!(suggested("collate", &collates).await);
}

#[tokio::test]
async fn refusals() {
    let collates = [
        json!({"prune": 1}),
        json!({"x": 1}),
        json!({"query": {}}),
        json!({"query": {"match_all": {}}}),
        json!({"query": {"source": {"nope": {}}}}),
        json!({"query": {"source": "no json"}}),
        json!({"query": {"source": "{{#a}}"}}),
        json!({"query": {"source": {"range": {"n": {"gt": "{{suggestion}}"}}}}}),
    ];
    assert_json_snapshot!(suggested("collate-refused", &collates).await);
}

/// The error of a stored script that is no template differs: OpenSearch compiles it.
#[tokio::test]
async fn stored_templates() {
    let id = unique_name("collate-template");
    let source = json!({"match_phrase": {"{{field}}": "{{suggestion}}"}});
    let script = json!({"script": {"lang": "mustache", "source": source}});
    let path = format!("/_scripts/{id}");
    ok("PUT", &path, Some(&script.to_string())).await;
    let collates = [
        json!({"query": {"id": id}, "params": {"field": "t"}, "prune": true}),
        json!({"query": {"id": id, "params": {"field": "t"}}}),
        json!({"query": {"id": "no-such-template"}}),
        json!({"query": {"id": "t", "lang": "mustache"}}),
        json!({"query": {"id": "t", "options": {"a": "b"}}}),
        json!({"query": {"id": "t", "source": "{}"}}),
        json!({"query": {"id": 5}}),
        json!({"query": {"source": "{}", "lang": "nope"}}),
        json!({"query": {"source": "{}", "options": {"a": "b"}}}),
    ];
    let shown = suggested("collate-stored", &collates).await.to_string();
    ok("DELETE", &path, None).await;
    let shown: Value = serde_json::from_str(&shown.replace(&id, "{template}")).unwrap();
    assert_json_snapshot!(shown);
}
