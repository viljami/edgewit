//! `terms_set`: how many of its terms a document needs, from a field or a script (ADR 0230).
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms-set/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// Six documents by number: languages in `k` and `t`, how many of them are needed in `need` and other fields.
async fn people(name: &str) -> Transcript {
    let mut t = Transcript::create(
        name,
        &json!({
            "settings": {"number_of_shards": 1},
            "mappings": {"properties": {
                "k": {"type": "keyword"},
                "t": {"type": "text"},
                "need": {"type": "integer"},
                "f": {"type": "float"},
                "b": {"type": "boolean"},
                "d": {"type": "date"},
                "l": {"type": "long"},
            }},
        }),
    )
    .await;
    let documents = [
        json!({"k": ["c++", "java", "php"], "t": "c java php", "need": 2, "f": 1.9, "l": [3, 1], "d": 2}),
        json!({"k": ["java", "php"], "t": "java php php", "need": 1, "f": 2.5, "l": [2], "d": 3}),
        json!({"k": ["c++"], "t": "c c c", "need": 1, "b": true}),
        json!({"k": ["java"], "t": "java", "need": 0}),
        json!({"k": ["php"], "t": "php and java and more words", "need": 3, "b": false}),
        json!({"k": ["java", "php"], "t": "none"}),
    ];
    for (n, document) in (1..).zip(documents) {
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

const FOUND: &str = "/{index}/_search?filter_path=hits.total.value,hits.hits._id,hits.hits._score,hits.hits.matched_queries,hits.hits.highlight,error.root_cause.type,error.root_cause.reason";

/// What each `terms_set` of `queries` finds.
async fn found(name: &str, queries: &[Value]) -> Value {
    let mut t = people(name).await;
    for query in queries {
        let body = json!({"query": {"terms_set": query}}).to_string();
        t.send("POST", FOUND, Some(&body)).await;
    }
    t.finish().await
}

#[tokio::test]
async fn needed_by_a_field() {
    let mut queries: Vec<Value> = ["need", "f", "b", "d", "l"]
        .map(|field| json!({"k": {"terms": ["java", "php"], "minimum_should_match_field": field}}))
        .to_vec();
    queries.extend([
        json!({"t": {"terms": ["c", "java", "php"], "minimum_should_match_field": "need"}}),
        json!({"t": {"terms": ["java", "php"], "minimum_should_match_field": "need", "boost": 2.5}}),
        json!({"k": {"terms": ["java", "java"], "minimum_should_match_field": "need", "_name": "twice"}}),
        json!({"k": {"terms": [], "minimum_should_match_field": "need"}}),
        json!({"need": {"terms": [1, "0"], "minimum_should_match_field": "need"}}),
        json!({"x": {"terms": ["java"], "minimum_should_match_field": "need"}}),
    ]);
    assert_json_snapshot!(found("terms-set-field", &queries).await);
}

#[tokio::test]
async fn needed_by_a_script() {
    let queries = [
        "2",
        "params.num_terms",
        "params.num_terms - 1",
        "1.7",
        "Math.min(params.num_terms, params.most)",
        "doc['need'].size() == 0 ? 1 : doc['need'].value",
        "if (doc['need'].size() == 0) { return 3 } return doc['need'].value",
        "doc.containsKey('x') ? 1 : 2",
        "-1",
    ]
    .map(|source| {
        let script = json!({"source": source, "params": {"most": 2}});
        json!({"k": {"terms": ["c++", "java", "php"], "minimum_should_match_script": script}})
    });
    assert_json_snapshot!(found("terms-set-script", &queries).await);
}

#[tokio::test]
async fn refusals() {
    let queries = [
        json!({}),
        json!({"k": {"terms": ["java"]}}),
        json!({"k": {"terms": ["java"], "minimum_should_match_field": "x"}}),
        json!({"k": {"terms": ["java"], "minimum_should_match": 1}}),
        json!({"k": {"terms": "java", "minimum_should_match_field": "need"}}),
        json!({"k": {"terms": [null], "minimum_should_match_field": "need"}}),
        json!({"k": {"terms": null, "minimum_should_match_field": "need"}}),
        json!({"k": {"terms": ["java"], "minimum_should_match_field": "need"}, "t": {"terms": ["c"]}}),
        json!({"k": {"terms": ["java"], "minimum_should_match_field": "need", "minimum_should_match_script": {"source": "1"}}}),
        json!({"need": {"terms": ["x"], "minimum_should_match_field": "need"}}),
        json!("k"),
    ];
    assert_json_snapshot!(found("terms-set-refused", &queries).await);
}

#[tokio::test]
async fn inside_other_searches() {
    let mut t = people("terms-set-inside").await;
    let both = json!({"terms_set": {"k": {"terms": ["java", "php"], "minimum_should_match_field": "need"}}});
    let text = json!({"terms_set": {"t": {"terms": ["java", "php"], "minimum_should_match_field": "need"}}});
    let bodies = [
        json!({"query": {"bool": {"must_not": both}}}),
        json!({"query": {"bool": {"filter": both, "should": {"term": {"k": "c++"}}}}}),
        json!({"query": {"constant_score": {"filter": both, "boost": 3}}}),
        json!({"query": text, "highlight": {"fields": {"t": {}}}}),
    ];
    for body in bodies {
        t.send("POST", FOUND, Some(&body.to_string())).await;
    }
    let query = json!({"query": both}).to_string();
    for id in ["1", "2"] {
        let path = format!("/{{index}}/_explain/{id}?filter_path=matched,explanation");
        t.send("POST", &path, Some(&query)).await;
    }
    t.send("POST", "/{index}/_count?filter_path=count", Some(&query))
        .await;
    let mut answers = t.finish().await;
    for answer in answers.as_array_mut().into_iter().flatten() {
        // OpenSearch explains the terms in an order of its own, another one in each process.
        if let Some(terms) = answer.pointer_mut("/body/explanation/details") {
            let terms = terms.as_array_mut().expect("a list of details");
            terms.sort_by_key(ToString::to_string);
        }
    }
    assert_json_snapshot!(answers);
}
