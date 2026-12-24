//! `more_like_this` as OpenSearch 3.10.1 answers it (ADR 0249).
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/more-like-this/>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
};

const TEXTS: [&str; 7] = [
    "quick brown fox jumps over the lazy dog",
    "quick quick fox runs home",
    "brown dogs sleep all day long quick",
    "the lazy cat sleeps",
    "fox fox fox dog",
    "a dog and a cat and a fox",
    "red green blue quick dog",
];

/// Seven documents in one shard, whose index maps `more` fields. All but the last have a `routing`.
async fn documents(more: &Value) -> String {
    let name = unique_name("more-like-this");
    let mut mappings = json!({"properties": {
        "t": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "u": {"type": "text"}, "k": {"type": "keyword"},
        "e": {"type": "text", "analyzer": "english"}, "v": {"type": "text", "term_vector": "yes"},
        "off": {"type": "text", "index": false}, "i": {"type": "integer"}, "m": {"type": "match_only_text"},
        "al": {"type": "alias", "path": "t"}, "nn": {"type": "object", "enabled": false},
    }});
    for (name, value) in more.as_object().unwrap() {
        mappings["properties"][name] = value.clone();
    }
    let index = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    put_index(&name, Some(&index)).await;
    let mut lines = String::new();
    for (id, text) in TEXTS.into_iter().enumerate() {
        let words: Vec<&str> = text.split(' ').collect();
        let ending = words[words.len() - 3..].join(" ");
        let mut line = json!({"index": {"_id": id.to_string()}});
        if id < TEXTS.len() - 1 {
            line["index"]["routing"] = json!("r");
        }
        let document = json!({
            "t": text, "u": ending, "k": words[0], "e": text, "v": text, "off": text, "i": id, "m": text,
            "nn": [{"x": text}],
        });
        writeln!(lines, "{line}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// Where Lucene counts the objects as documents too, and OpenSearch adds a clause to every query.
fn nested() -> Value {
    json!({"nn": {"type": "nested", "properties": {"x": {"type": "text"}}}})
}

/// What each of `queries` finds, by the text of the query.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = documents(&json!({})).await;
    let mut all = Map::new();
    for query in queries {
        let shown = query["more_like_this"].to_string().replace('"', "");
        all.insert(shown, found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    all
}

/// `more_like_this` for `like` in `t`, with the parameters of `more` and no least for a word.
fn like(like: &Value, more: &Value) -> Value {
    let mut all = json!({"like": like, "fields": ["t"], "min_term_freq": 1, "min_doc_freq": 1});
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    json!({"more_like_this": all})
}

#[tokio::test]
async fn texts() {
    let two = json!("quick dog");
    let mut queries = vec![
        json!({"more_like_this": {"like": "quick dog", "fields": ["t"]}}),
        like(&json!(["quick", 5, true]), &json!({})),
        like(&json!("zebra"), &json!({})),
        like(&json!(""), &json!({})),
        like(&two, &json!({"unlike": "dog"})),
        like(&two, &json!({"unlike": {"_id": "4"}})),
        like(&two, &json!({"stop_words": ["dog"]})),
        like(&two, &json!({"boost_terms": 2})),
        like(&two, &json!({"boost": 3, "_name": "x"})),
        like(&two, &json!({"minimum_should_match": "100%"})),
        like(&two, &json!({"min_doc_freq": 1.5, "max_doc_freq": "4"})),
        like(
            &two,
            &json!({"analyzer": null, "minimum_should_match": null, "unlike": null}),
        ),
        like(&json!("quick dogs"), &json!({"fields": ["e"]})),
        like(
            &json!("quick dogs"),
            &json!({"fields": ["e"], "analyzer": "standard"}),
        ),
        like(
            &json!("quick dogs"),
            &json!({"fields": ["e"], "analyzer": "missing"}),
        ),
        like(&json!("quick"), &json!({"fields": ["k"]})),
    ];
    for fields in [
        ["u", "t"],
        ["t", "u"],
        ["al", "missing"],
        ["missing", "t"],
        ["off", "k"],
        ["t*", "u"],
    ] {
        queries.push(like(&two, &json!({"fields": fields})));
    }
    let ignored = |fields: &[&str]| json!({"fields": fields, "fail_on_unsupported_field": false});
    queries.push(like(&two, &ignored(&["i", "t"])));
    queries.push(like(&two, &ignored(&["i"])));
    for limit in [
        "max_query_terms",
        "min_term_freq",
        "min_doc_freq",
        "max_doc_freq",
        "min_word_length",
        "max_word_length",
    ] {
        queries.push(like(&json!("quick dog fox fox lazy"), &json!({limit: 2})));
        if limit != "max_query_terms" {
            queries.push(like(&json!("quick dog fox fox lazy"), &json!({limit: -1})));
        }
    }
    assert_json_snapshot!(compared(queries).await);
}

/// The documents have a routing, which one that is liked must name.
#[tokio::test]
async fn documents_of_the_index() {
    let of = |id: &str| json!({"_id": id, "routing": "r"});
    let mut named = of("0");
    named["fields"] = json!(["t.k", "k"]);
    let mut old = of("0");
    old["version"] = json!(7);
    let queries = [
        like(&of("0"), &json!({})),
        like(&of("0"), &json!({"include": true})),
        like(&json!({"_id": "6"}), &json!({"fields": null})),
        like(
            &json!({"_id": "6"}),
            &json!({"fields": null, "minimum_should_match": 1}),
        ),
        like(&of("0"), &json!({"fields": ["t", "k"], "include": true})),
        like(&of("0"), &json!({"fields": ["al"]})),
        like(&of("0"), &json!({"fields": ["t*"]})),
        like(&of("0"), &json!({"fields": ["v", "e"]})),
        like(&of("0"), &json!({"fields": ["nn.x"]})),
        like(&of("0"), &json!({"boost": 2, "boost_terms": 1})),
        like(&of("0"), &json!({"unlike": of("4")})),
        like(&of("0"), &json!({"unlike": ["dog", "zebra"]})),
        like(&of("0"), &json!({"max_query_terms": 3})),
        like(&json!([of("0"), "quick dog"]), &json!({})),
        like(&json!([of("0"), of("1"), of("missing")]), &json!({})),
        like(&of("missing"), &json!({})),
        like(&json!({"_id": "1", "_index": "missing"}), &json!({})),
        like(&named, &json!({"include": true})),
        like(&old, &json!({})),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn documents_of_the_request() {
    let document = json!({"t": "quick dog", "u": "lazy cat"});
    let of = |document: &Value| json!([{"doc": document}]);
    let queries = [
        like(&of(&document), &json!({})),
        like(&of(&document), &json!({"minimum_should_match": 2})),
        like(&json!({"doc": document, "fields": ["u"]}), &json!({})),
        like(&of(&json!({"i": "none", "t": "quick"})), &json!({})),
        like(&of(&json!({"e": "quick dogs"})), &json!({})),
        like(
            &json!({"doc": {"e": "quick dogs"}, "per_field_analyzer": {"e": "whitespace"}}),
            &json!({}),
        ),
        like(
            &json!("quick fox"),
            &json!({"unlike": {"doc": {"t": "fox"}}}),
        ),
        like(
            &json!([{"doc": {"t": "quick fox"}}]),
            &json!({"unlike": {"doc": {"t": "fox"}}}),
        ),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn refused() {
    let one = json!("a");
    let mut queries = vec![
        json!({"more_like_this": []}),
        json!({"more_like_this": {}}),
        json!({"more_like_this": {"like": "a"}}),
        like(&json!(null), &json!({})),
        like(&json!([]), &json!({})),
        like(&json!([null]), &json!({})),
        like(&json!([["a"]]), &json!({})),
        like(&one, &json!({"max_query_terms": 0})),
        like(&one, &json!({"min_doc_freq": "x"})),
        like(&one, &json!({"include": "yes"})),
        like(&one, &json!({"stop_words": "a"})),
        like(&one, &json!({"boost": "x"})),
        like(&json!("quick"), &json!({"boost_terms": -2})),
        like(&one, &json!({"minimum_should_match": "x"})),
        like(&one, &json!({"analyzer": ["standard"]})),
        like(&one, &json!({"min_shingle": 1})),
        like(&json!({"_id": "0"}), &json!({})),
    ];
    for fields in [
        json!([]),
        json!("t"),
        json!(["t", null]),
        json!(["i"]),
        json!(["m"]),
        json!(["_id"]),
        json!(["nn"]),
    ] {
        queries.push(like(&one, &json!({"fields": fields})));
    }
    for item in [
        json!({}),
        json!({"_id": "0", "doc": {}}),
        json!({"id": "0"}),
        json!({"_id": null}),
        json!({"_id": "0", "fields": "t"}),
        json!({"_id": "0", "version": "x"}),
        json!({"_id": "0", "version_type": "x"}),
        json!({"_id": "0", "per_field_analyzer": {"t": 1}}),
    ] {
        queries.push(like(&item, &json!({})));
    }
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn inside_other_queries() {
    let one = like(&json!("quick dog"), &json!({}));
    let two = like(&json!({"_id": "0", "routing": "r"}), &json!({}));
    let inside = json!({"nested": {"path": "nn", "query": like(&json!("quick dog"), &json!({"fields": ["nn.x"]}))}});
    let name = documents(&nested()).await;
    let mut all = Map::new();
    for (what, query) in [
        ("filter", json!({"bool": {"filter": [two]}})),
        (
            "must",
            json!({"bool": {"must": [one], "must_not": [{"term": {"t": "red"}}]}}),
        ),
        (
            "should",
            json!({"bool": {"should": [two, {"match": {"t": "fox"}}]}}),
        ),
        (
            "constant",
            json!({"constant_score": {"filter": one, "boost": 3}}),
        ),
        (
            "best",
            json!({"dis_max": {"queries": [one, two], "tie_breaker": 0.5}}),
        ),
        ("nested", inside),
    ] {
        all.insert(what.to_owned(), found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// What the other endpoints that take a query do with it.
#[tokio::test]
async fn elsewhere() {
    let name = documents(&json!({})).await;
    let query = json!({"query": like(&json!([{"_id": "0", "routing": "r"}, "quick"]), &json!({}))});
    let text = query.to_string();
    let mut all = Map::new();
    for path in ["_count", "_explain/1?routing=r", "_explain/0?routing=r"] {
        let answer = ok("POST", &format!("/{name}/{path}"), Some(&text)).await;
        all.insert(
            path.to_owned(),
            json!([
                answer["count"],
                answer["matched"],
                answer["explanation"]["value"]
            ]),
        );
    }
    let lines = format!("{}\n{text}\n{{}}\n{text}\n", json!({"index": name}));
    let answer = ok("POST", &format!("/{name}/_msearch"), Some(&lines)).await;
    let answers = answer["responses"].as_array().unwrap().iter();
    let scores = answers
        .map(|answer| answer["hits"]["max_score"].clone())
        .collect();
    all.insert("_msearch".to_owned(), scores);
    let answer = ok(
        "POST",
        &format!("/{name}/_delete_by_query?refresh=true"),
        Some(&text),
    )
    .await;
    all.insert("_delete_by_query".to_owned(), answer["deleted"].clone());
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// Every index likes the document that it has itself, and chooses words by its own documents.
#[tokio::test]
async fn several_indices() {
    let (one, two) = (documents(&json!({})).await, documents(&json!({})).await);
    ok(
        "DELETE",
        &format!("/{two}/_doc/0?routing=r&refresh=true"),
        None,
    )
    .await;
    let alias = unique_name("liked");
    let actions = json!({"actions": [{"add": {"indices": [one, two], "alias": alias}}]});
    ok("POST", "/_aliases", Some(&actions.to_string())).await;
    let mut all = Map::new();
    let both = format!("{one},{two}");
    for (what, target) in [("both", &both), ("alias", &alias), ("one", &two)] {
        for (which, index) in [("own", None), ("named", Some(&one))] {
            let mut item = json!({"_id": "0", "routing": "r"});
            if let Some(index) = index {
                item["_index"] = json!(index);
            }
            let body = json!({"query": like(&item, &json!({"include": true}))}).to_string();
            let (_, answer) = call("POST", &format!("/{target}/_search"), Some(&body)).await;
            let hits = answer["hits"]["hits"].as_array().unwrap().iter();
            let hits: Value = hits
                .map(|hit| {
                    let index = if hit["_index"] == *one { "one" } else { "two" };
                    json!([index, hit["_id"], hit["_score"]])
                })
                .collect();
            all.insert(format!("{what}, {which}"), hits);
        }
    }
    delete_index_quietly(&one).await;
    delete_index_quietly(&two).await;
    assert_json_snapshot!(all);
}

/// Without `fields`, a text is looked for in those that the index searches by default.
#[tokio::test]
async fn default_fields() {
    let name = documents(&nested()).await;
    let settings = json!({"index.query.default_field": ["t", "u"]}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&settings)).await;
    let mut all = Map::new();
    for liked in [json!("quick dog"), json!({"_id": "0", "routing": "r"})] {
        let query = like(&liked, &json!({"fields": null}));
        all.insert(
            liked.to_string().replace('"', ""),
            found(&name, &query).await,
        );
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// How a query is shown before a shard chooses its words.
#[tokio::test]
async fn shown() {
    let name = documents(&json!({})).await;
    let item = json!({"_id": "0", "routing": "r"});
    let queries = [
        like(&json!(["quick dog", "fox"]), &json!({"boost": 2})),
        like(&json!([item, "fox"]), &json!({"include": true})),
        like(&item, &json!({"include": true, "boost": 2})),
        like(&json!("a"), &json!({"fields": ["i"]})),
    ];
    let mut all = Map::new();
    for query in queries {
        let body = json!({"query": query}).to_string();
        let path = format!("/{name}/_validate/query?explain=true");
        let answer = ok("POST", &path, Some(&body)).await;
        let explained = &answer["explanations"][0];
        // An error has the id of the index.
        let shown = explained
            .get("explanation")
            .cloned()
            .unwrap_or(explained["valid"].clone());
        all.insert(query["more_like_this"].to_string().replace('"', ""), shown);
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}
