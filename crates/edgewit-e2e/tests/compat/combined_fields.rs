//! `combined_fields` as OpenSearch 3.10.1 answers it, and the conditions of `minimum_should_match` (ADR 0248).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/combined-fields/>

use std::fmt::Write;

use insta::{assert_json_snapshot, with_settings};
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
};

/// Seven documents in one shard.
async fn documents() -> String {
    let name = unique_name("combined-fields");
    let synonyms = json!({"type": "synonym_graph", "synonyms": ["quick, fast", "new york, ny"]});
    let analysis = json!({
        "filter": {"long": synonyms},
        "analyzer": {"graph": {"tokenizer": "standard", "filter": ["lowercase", "long"]}},
    });
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text"}, "v": {"type": "text"},
        "stopped": {"type": "text", "analyzer": "stop"}, "named": {"type": "text", "analyzer": "standard"},
        "one": {"type": "text", "norms": false}, "other": {"type": "text", "norms": false},
        "g": {"type": "text", "search_analyzer": "graph"}, "h": {"type": "text", "search_analyzer": "graph"},
        "plain": {"type": "text", "similarity": "boolean"}, "once": {"type": "text", "index_options": "docs"},
        "off": {"type": "text", "index": false}, "k": {"type": "keyword"}, "i": {"type": "integer"},
        "m": {"type": "match_only_text"}, "typed": {"type": "search_as_you_type"},
        "o": {"properties": {"a": {"type": "text"}, "b": {"type": "text"}}},
    });
    let index = json!({
        "settings": {"number_of_shards": 1, "analysis": analysis}, "mappings": {"properties": properties},
    });
    put_index(&name, Some(&index)).await;
    let texts = [
        ("quick brown fox", "the lazy dog"),
        (
            "lazy quick",
            "quick quick dog jumps over a very long list of words here",
        ),
        ("dog", ""),
        ("fox", "fox brown brown"),
        ("new york is big and ny too", "quick"),
        ("the quick fox and a dog", "fast"),
        ("nothing", "at all"),
    ];
    let mut lines = String::new();
    for (id, (t, u)) in texts.into_iter().enumerate() {
        let document = json!({
            "t": t, "u": u, "stopped": t, "named": t, "one": t, "other": u, "g": t, "h": u, "plain": t, "once": u,
            "off": t, "k": t, "i": id, "m": t, "typed": t, "o": {"a": t, "b": u},
        });
        let line = json!({"index": {"_id": id.to_string()}});
        writeln!(lines, "{line}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// What each of `queries` finds, by the text of the query.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = documents().await;
    let mut all = Map::new();
    for query in queries {
        let shown = query.to_string().replace('"', "");
        all.insert(shown, found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    all
}

fn combined(query: &str, fields: &Value) -> Value {
    json!({"combined_fields": {"query": query, "fields": fields}})
}

/// `combined_fields` for `query` in `t` and `u`, with the parameters of `more`.
fn with(query: &str, more: &Value) -> Value {
    let mut all = combined(query, &json!(["t", "u"]));
    for (name, value) in more.as_object().unwrap() {
        all["combined_fields"][name] = value.clone();
    }
    all
}

#[tokio::test]
async fn words_and_weights() {
    let two = "quick dog";
    let queries = [
        combined(two, &json!(["t", "u"])),
        combined(two, &json!(["t^3", "u"])),
        combined(two, &json!(["t^2.5", "u^1.5"])),
        combined(two, &json!("t")),
        combined(two, &json!(["t", "t^3"])),
        combined(two, &json!(["o.*"])),
        combined(two, &json!(["missing", "t"])),
        combined(two, &json!(["missing"])),
        combined(two, &json!([])),
        combined(two, &json!(["one", "other"])),
        combined(two, &json!(["plain", "t"])),
        combined(two, &json!(["once", "t"])),
        combined(two, &json!(["off", "t"])),
        combined(two, &json!(["off"])),
        combined("", &json!(["t"])),
        combined("quick quick", &json!(["t", "u"])),
        combined("Quick zebra", &json!(["t", "u"])),
        with(two, &json!({"operator": "and"})),
        with(two, &json!({"boost": 2, "_name": "x"})),
        with(two, &json!({"boost": 0})),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn synonyms() {
    let fields = json!(["g", "h"]);
    let all = |query: &str| json!({"combined_fields": {"query": query, "fields": fields, "operator": "and"}});
    let queries = [
        combined("quick", &fields),
        combined("quick dog", &fields),
        combined("new york dog", &fields),
        combined("ny", &fields),
        all("quick"),
        all("quick dog"),
        all("ny dog"),
    ];
    assert_json_snapshot!(compared(queries).await);
}

/// Also in the other queries that take it.
#[tokio::test]
async fn minimums() {
    let words = "quick dog fox";
    let mut queries = Vec::new();
    for minimum in [
        json!(2),
        json!("2"),
        json!("-1"),
        json!("70%"),
        json!("-30%"),
        json!("5"),
        json!("2<70%"),
        json!("3<1"),
        json!("1<-1 2<3"),
        json!("2 < 1"),
        json!("1<2<3"),
        json!(null),
    ] {
        queries.push(with(words, &json!({"minimum_should_match": minimum})));
        if !minimum.is_null() {
            queries
                .push(json!({"match": {"t": {"query": words, "minimum_should_match": minimum}}}));
        }
    }
    queries.push(with("quick", &json!({"minimum_should_match": 2})));
    queries.push(with(
        words,
        &json!({"minimum_should_match": 1, "operator": "and"}),
    ));
    let clause = |word: &str| json!({"term": {"t": word}});
    queries.push(json!({"bool": {
        "should": [clause("quick"), clause("dog"), clause("fox")], "minimum_should_match": "2<70%",
    }}));
    queries.push(json!({"query_string": {
        "query": words, "default_field": "t", "minimum_should_match": "2<70%",
    }}));
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn refused() {
    let any = json!(["t"]);
    let mut queries = vec![
        json!({"combined_fields": []}),
        json!({"combined_fields": {}}),
        json!({"combined_fields": {"t": "a"}}),
        with("a", &json!({"query": null})),
        with("a", &json!({"query": 5})),
        with("a", &json!({"fields": null})),
        with("a", &json!({"fields": ["t^x"]})),
        with("a", &json!({"fields": ["t", null]})),
        with("a", &json!({"fields": {"t": 1}})),
        with("a", &json!({"operator": "xor"})),
        with("a", &json!({"boost": "x"})),
        with("a", &json!({"boost": null})),
        with("a", &json!({"analyzer": "standard"})),
        with("a", &json!({"minimum_should_match": []})),
        with("a", &json!({"minimum_should_match": "x"})),
        with("a", &json!({"minimum_should_match": "1.5"})),
        combined("a", &json!(["t^0.5"])),
        json!({"bool": {"filter": [combined("a", &json!(["t^0.5"])), combined("a", &any)]}}),
    ];
    for fields in [
        ["i", "t"],
        ["k", "t"],
        ["m", "t"],
        ["typed", "t"],
        ["_id", "t"],
        ["stopped", "t"],
        ["named", "t"],
        ["g", "t"],
        ["one", "t"],
    ] {
        queries.push(combined("a", &json!(fields)));
    }
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn inside_other_queries() {
    let one = combined("quick", &json!(["t", "u"]));
    let two = combined("quick dog", &json!(["t^2", "u"]));
    let queries = [
        json!({"bool": {"filter": [two]}}),
        json!({"bool": {"must": [two], "must_not": [{"term": {"t": "new"}}]}}),
        json!({"bool": {"should": [two, {"match": {"t": "fox"}}]}}),
        json!({"constant_score": {"filter": one, "boost": 3}}),
        json!({"dis_max": {"queries": [one, two], "tie_breaker": 0.5}}),
    ];
    assert_json_snapshot!(compared(queries).await);
}

/// How a query is shown, and what it marks.
#[tokio::test]
async fn shown() {
    let name = documents().await;
    let two = combined("quick dog", &json!(["t^2", "u"]));
    let queries = [
        two.clone(),
        with(
            "quick dog fox",
            &json!({"minimum_should_match": "2<70%", "boost": 2}),
        ),
        with("quick dog", &json!({"operator": "and"})),
        combined("ny dog", &json!(["g", "h"])),
        combined("!", &json!(["t"])),
        combined("a", &json!(["missing"])),
        json!({"bool": {"must": [two], "filter": [combined("a", &json!(["t"]))]}}),
        json!({"dis_max": {"queries": [two, {"match": {"t": "quick dog"}}]}}),
    ];
    let mut all = Map::new();
    for query in queries {
        let body = json!({"query": query}).to_string();
        let path = format!("/{name}/_validate/query?explain=true");
        let answer = ok("POST", &path, Some(&body)).await;
        let text = query.to_string().replace('"', "");
        all.insert(text, answer["explanations"][0]["explanation"].clone());
    }
    let body = json!({"query": two, "sort": "i", "highlight": {"fields": {"t": {}, "u": {}}}});
    let answer = ok("POST", &format!("/{name}/_search"), Some(&body.to_string())).await;
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    all.insert(
        "highlight".to_owned(),
        hits.map(|hit| hit["highlight"].clone()).collect(),
    );
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

#[rstest]
#[case::weights("weights", "1", combined("quick", &json!(["t^2", "u"])))]
#[case::two_words("two words", "0", combined("quick dog", &json!(["t", "u"])))]
#[case::without_norms("without norms", "1", combined("quick", &json!(["one", "other"])))]
#[case::nothing("nothing", "2", combined("quick", &json!(["t", "u"])))]
#[tokio::test]
async fn explained(#[case] what: &str, #[case] id: &str, #[case] query: Value) {
    let name = documents().await;
    let body = json!({"query": query}).to_string();
    let answer = ok("POST", &format!("/{name}/_explain/{id}"), Some(&body)).await;
    delete_index_quietly(&name).await;
    with_settings!({snapshot_suffix => what}, { assert_json_snapshot!(answer["explanation"]); });
}
