//! `intervals` as OpenSearch 3.10.1 answers it (ADR 0245).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/intervals/>

use std::fmt::Write as _;

use insta::{assert_json_snapshot, with_settings};
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

mod refused;

const TEXTS: [&str; 12] = [
    "my favorite food is cold porridge",
    "when it's cold my favorite food is porridge",
    "the quick brown fox jumps over the lazy dog",
    "fox quick the brown dog",
    "quick quick brown brown fox fox",
    "new york is a city in new york state",
    "ny city",
    "cold cold porridge is cold",
    "favorite of my food",
    "brown quick",
    "porridge",
    "my food my favorite food my",
];

/// The filters, by what they keep: the places that lie so to those of another rule.
const RELATIONS: [&str; 8] = [
    "containing",
    "contained_by",
    "not_containing",
    "not_contained_by",
    "overlapping",
    "not_overlapping",
    "before",
    "after",
];

/// Each of [`TEXTS`] in `t`, in fields that index it otherwise, and in an object of its own.
pub async fn texts() -> String {
    let name = unique_name("intervals");
    let analysis = json!({
        "filter": {
            "long": {"type": "synonym_graph", "synonyms": ["ny, new york", "fast, quick"]},
            "short": {"type": "synonym", "synonyms": ["cold, chilly"]},
            "stop": {"type": "stop", "stopwords": ["the"]},
        },
        "analyzer": {
            "graph": {"tokenizer": "standard", "filter": ["lowercase", "long"]},
            "stacked": {"tokenizer": "standard", "filter": ["lowercase", "stop", "short"]},
            "stopped": {"tokenizer": "standard", "filter": ["lowercase", "stop"]},
        },
    });
    let properties = json!({
        "t": {"type": "text"}, "al": {"type": "alias", "path": "t"},
        "stopped": {"type": "text", "analyzer": "stopped"},
        "prefixed": {"type": "text", "index_prefixes": {}},
        "k": {"type": "keyword"}, "n": {"type": "long"}, "m": {"type": "match_only_text"},
        "freqs": {"type": "text", "index_options": "freqs"}, "off": {"type": "text", "index": false},
        "typed": {"type": "search_as_you_type"},
        "o": {"type": "nested", "properties": {"t": {"type": "text"}}},
    });
    let index = json!({
        "settings": {"number_of_shards": 1, "analysis": analysis}, "mappings": {"properties": properties},
    });
    put_index(&name, Some(&index)).await;
    let mut lines = String::new();
    for (n, text) in TEXTS.into_iter().enumerate() {
        let document = json!({
            "t": text, "stopped": text, "prefixed": text, "k": text, "n": n, "m": text, "freqs": text, "off": text,
            "typed": text, "o": [{"t": text}],
        });
        let _ = writeln!(
            lines,
            "{}\n{document}",
            json!({"index": {"_id": n.to_string()}})
        );
    }
    let path = format!("/{name}/_bulk?refresh=true");
    let saved = ok("POST", &path, Some(&lines)).await;
    assert_eq!(saved["errors"], json!(false), "{saved}");
    name
}

/// The score of each document that `query` finds in the index `name`, or why it is refused.
pub async fn found(name: &str, query: &Value) -> Value {
    let body = json!({"query": query, "_source": false, "size": 20});
    let path = format!("/{name}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    if status != 200 {
        let error = &answer["error"];
        let cause = &error["root_cause"][0];
        return json!(
            format!(
                "{status} {} {} {}",
                error["type"], cause["type"], cause["reason"]
            )
            .replace('"', "")
        );
    }
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let mut scores: Vec<(u32, String)> = hits
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap().parse().unwrap();
            (id, format!("{id}: {}", hit["_score"]))
        })
        .collect();
    scores.sort_unstable();
    let shown: Vec<String> = scores.into_iter().map(|(_, shown)| shown).collect();
    json!(shown.join(", "))
}

/// What each of `queries` finds, by the text of the query.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = texts().await;
    let mut all = Map::new();
    for query in queries {
        let shown = query.to_string().replace('"', "");
        all.insert(shown, found(&name, &json!({"intervals": query})).await);
    }
    delete_index_quietly(&name).await;
    all
}

/// Each of `rules` on the field `t`.
fn on_t(rules: impl IntoIterator<Item = Value>) -> Vec<Value> {
    rules.into_iter().map(|rule| json!({"t": rule})).collect()
}

/// `body` with the members of `more`.
fn with(mut body: Value, more: &Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn text(query: &str) -> Value {
    json!({"match": {"query": query}})
}

fn text_with(query: &str, more: &Value) -> Value {
    json!({"match": with(json!({"query": query}), more)})
}

fn all_of(rules: &[Value], more: &Value) -> Value {
    json!({"all_of": with(json!({"intervals": rules}), more)})
}

fn any_of(rules: &[Value]) -> Value {
    json!({"any_of": {"intervals": rules}})
}

#[tokio::test]
async fn words_of_a_text() {
    let phrase = json!({"max_gaps": 0, "ordered": true});
    let rules = [
        text("my favorite food"),
        text_with("my favorite food", &phrase),
        text_with("my favorite food", &json!({"max_gaps": 0})),
        text_with("food my", &json!({"max_gaps": 1})),
        text_with("food my", &json!({"max_gaps": "1", "mode": "ORDERED"})),
        text_with("quick brown", &json!({"mode": "unordered_no_overlap"})),
        text_with(
            "quick brown fox",
            &json!({"mode": "unordered_no_overlap", "max_gaps": 1}),
        ),
        text_with(
            "quick brown",
            &json!({"ordered": true, "mode": "unordered"}),
        ),
        text("quick quick"),
        text_with("quick quick", &json!({"ordered": "true"})),
        text_with("quick quick brown", &json!({"max_gaps": 0})),
        text_with("cold porridge", &json!({"max_gaps": -5})),
        text("zzz"),
        text("cold zzz"),
        text_with("ny city", &json!({"analyzer": "graph"})),
        text_with(
            "ny city",
            &with(phrase.clone(), &json!({"analyzer": "graph"})),
        ),
        text_with("fast fox", &json!({"analyzer": "graph"})),
        text_with("chilly the porridge", &json!({"analyzer": "stacked"})),
        text_with(
            "the fox jumps the lazy dog",
            &with(phrase.clone(), &json!({"analyzer": "stopped"})),
        ),
        text_with(
            "fox jumps over the lazy dog",
            &with(phrase, &json!({"analyzer": "stopped"})),
        ),
        text_with("Cold", &json!({"analyzer": "missing"})),
        with(text("cold"), &json!({"boost": 2})),
        with(text("cold"), &json!({"boost": "0.5", "_name": "x"})),
    ];
    assert_json_snapshot!(compared(on_t(rules)).await);
}

#[tokio::test]
async fn combinations() {
    let none = json!({});
    let favorite = text_with("my favorite food", &json!({"max_gaps": 0, "ordered": true}));
    let food = any_of(&[text("hot water"), text("cold porridge")]);
    let (quick, brown, fox) = (text("quick"), text("brown"), text("fox"));
    let rules = [
        all_of(&[favorite.clone(), food.clone()], &none),
        all_of(&[favorite, food], &json!({"ordered": true})),
        all_of(&[quick.clone(), brown.clone()], &json!({"max_gaps": 0})),
        all_of(
            &[quick.clone(), brown.clone()],
            &json!({"max_gaps": 0, "mode": "ordered"}),
        ),
        all_of(&[text("quick brown"), fox.clone()], &json!({"max_gaps": 2})),
        all_of(
            &[fox.clone(), brown, quick.clone()],
            &json!({"mode": "unordered_no_overlap", "max_gaps": 0}),
        ),
        any_of(&[quick.clone(), text("porridge")]),
        any_of(&[quick.clone(), text("quick brown")]),
        any_of(&[
            text_with("brown fox", &json!({"max_gaps": 0, "ordered": true})),
            fox,
        ]),
        any_of(&[]),
        json!({"any_of": {"intervals": quick}}),
        all_of(
            &[any_of(&[text("my"), text("my favorite")]), text("food")],
            &json!({"max_gaps": 0, "ordered": true}),
        ),
        all_of(&[text("my"), text("my"), text("my")], &none),
        all_of(&[text("my favorite"), text("my favorite")], &none),
        all_of(&[text("zzz"), text("my")], &none),
        all_of(&[any_of(&[text("zzz"), text("my")]), text("food")], &none),
        all_of(&[text("my")], &json!({"max_gaps": 0})),
    ];
    assert_json_snapshot!(compared(on_t(rules)).await);
}

/// A text of two words and one word, a combination, and alternatives, each by all the filters.
#[rstest]
#[case::text(json!({"match": {"query": "favorite food"}}), text("my"))]
#[case::word(json!({"match": {"query": "quick"}}), text("brown fox"))]
#[case::combination(json!({"all_of": {"intervals": [text("quick"), text("fox")]}}), text("brown"))]
#[case::alternatives(
    json!({"any_of": {"intervals": [text("quick"), text("quick brown")]}}),
    any_of(&[text("fox"), text("the fox")])
)]
#[case::nowhere(json!({"match": {"query": "quick"}}), text("zzz"))]
#[tokio::test]
async fn filters(#[case] rule: Value, #[case] other: Value) {
    let (kind, body) = rule.as_object().unwrap().iter().next().unwrap();
    let rules = RELATIONS.map(|relation| {
        let filter = json!({"filter": {relation: other}});
        json!({kind: with(body.clone(), &filter)})
    });
    let first = &other
        .to_string()
        .replace(|c: char| !c.is_alphanumeric(), "");
    let all = compared(on_t(rules)).await;
    with_settings!({snapshot_suffix => format!("{kind}_{first}")}, { assert_json_snapshot!(all); });
}

#[tokio::test]
async fn patterns() {
    let near = |term: &str, more: Value| json!({"fuzzy": with(json!({"term": term}), &more)});
    let wildcard =
        |pattern: &str, more: Value| json!({"wildcard": with(json!({"pattern": pattern}), &more)});
    let regexp =
        |pattern: &str, more: Value| json!({"regexp": with(json!({"pattern": pattern}), &more)});
    let none = json!({});
    let rules = [
        json!({"prefix": {"prefix": "fo"}}),
        json!({"prefix": {"prefix": "FO"}}),
        json!({"prefix": {"prefix": "", "analyzer": "missing"}}),
        json!({"prefix": {"prefix": "p", "use_field": "prefixed"}}),
        json!({"prefix": {"prefix": "po", "use_field": "prefixed"}}),
        json!({"prefix": {"prefix": "porridge", "use_field": "prefixed"}}),
        wildcard("f?x", none.clone()),
        wildcard("F*", none.clone()),
        wildcard("*", json!({"max_expansions": 3})),
        wildcard("*", json!({"max_expansions": 3000})),
        wildcard("*", json!({"max_expansions": 0})),
        wildcard("f*", json!({"use_field": "stopped", "analyzer": "stopped"})),
        regexp("f.*", none.clone()),
        regexp("F.*", none.clone()),
        regexp("F.*", json!({"case_insensitive": true})),
        regexp("f(", json!({"max_expansions": 2})),
        regexp("f<1-3>", json!({"flags": "NONE"})),
        regexp(
            "fo(x|od)",
            json!({"flags_value": 0, "use_field": "stopped"}),
        ),
        near("fix", none.clone()),
        near("FIX", none),
        near("porrige", json!({"fuzziness": "1"})),
        near("quikc", json!({"fuzziness": 1})),
        near("quikc", json!({"fuzziness": 1, "transpositions": false})),
        near("quikc", json!({"fuzziness": 1, "prefix_length": 4})),
        near("fox", json!({"fuzziness": 0, "use_field": "stopped"})),
        near("fox", json!({"fuzziness": "AUTO:1,2"})),
        near("fox", json!({"prefix_length": -1})),
        all_of(
            &[json!({"prefix": {"prefix": "fo"}}), text("my")],
            &json!({"max_gaps": 1}),
        ),
        all_of(
            &[
                json!({"wildcard": {"pattern": "*o*"}}),
                json!({"prefix": {"prefix": "b"}}),
            ],
            &json!({"mode": "ordered", "max_gaps": 0}),
        ),
    ];
    assert_json_snapshot!(compared(on_t(rules)).await);
}

#[tokio::test]
async fn fields() {
    let mut queries = Vec::new();
    for field in [
        "k",
        "n",
        "m",
        "freqs",
        "off",
        "typed",
        "typed._2gram",
        "typed._index_prefix",
        "stopped",
        "missing",
        "missing.x",
        "o",
        "o.t",
        "_id",
    ] {
        queries.push(json!({field: text("cold porridge")}));
        queries.push(json!({"t": text_with("cold", &json!({"use_field": field}))}));
    }
    for field in ["k", "n", "freqs", "missing"] {
        queries.push(json!({field: {"prefix": {"prefix": "p"}}}));
        queries.push(json!({field: {"wildcard": {"pattern": "p*"}}}));
        queries.push(json!({"t": {"fuzzy": {"term": "cold", "use_field": field}}}));
    }
    let filter = json!({"use_field": "stopped", "filter": {"before": text("the porridge")}});
    queries.push(json!({"t": text_with("cold", &filter)}));
    // The filter reads its words as `stopped` does, and looks for them in `t`.
    let filter = json!({"use_field": "stopped", "filter": {"after": {"prefix": {"prefix": "th"}}}});
    queries.push(json!({"t": text_with("dog", &filter)}));
    let filter = json!({"use_field": "stopped", "filter": {"after": text("the quick")}});
    queries.push(json!({"t": text_with("dog", &filter)}));
    assert_json_snapshot!(compared(queries).await);
}

/// What a hit marks, and how Lucene shows the query.
#[tokio::test]
async fn shown() {
    let name = texts().await;
    let phrase = json!({"max_gaps": 0, "ordered": true});
    let rules = [
        text("my food"),
        text_with(
            "ny city",
            &with(phrase.clone(), &json!({"analyzer": "graph"})),
        ),
        text_with(
            "quick brown fox",
            &json!({"mode": "unordered_no_overlap", "max_gaps": 1}),
        ),
        text_with(
            "the fox jumps the dog",
            &with(phrase, &json!({"analyzer": "stopped"})),
        ),
        text("quick quick"),
        text_with("quick quick", &json!({"ordered": true})),
        all_of(
            &[text("quick"), text("quick"), text("fox")],
            &json!({"ordered": true}),
        ),
        text_with("cold", &json!({"use_field": "stopped"})),
        text_with(
            "cold",
            &json!({"filter": {"before": {"prefix": {"prefix": "po"}}}}),
        ),
        text_with(
            "cold",
            &json!({"filter": {"after": {"wildcard": {"pattern": "f?od"}}}}),
        ),
        text_with("quick", &json!({"filter": {"not_containing": text("fox")}})),
        text_with(
            "fox",
            &json!({"filter": {"not_contained_by": {"fuzzy": {"term": "quikc"}}}}),
        ),
        text_with("fox", &json!({"filter": {"overlapping": text("fox dog")}})),
        text_with(
            "fox",
            &json!({"filter": {"not_overlapping": text("brown dog")}}),
        ),
        text_with(
            "quick fox",
            &json!({"filter": {"containing": text("brown")}}),
        ),
        text_with(
            "quick",
            &json!({"filter": {"contained_by": text("fox dog")}}),
        ),
        json!({"prefix": {"prefix": "po", "use_field": "prefixed"}}),
        json!({"prefix": {"prefix": "p", "use_field": "prefixed"}}),
        any_of(&[text("quick"), text("quick brown"), text("quick")]),
        any_of(&[]),
    ];
    let mut all = Map::new();
    for rule in rules {
        let query = json!({"intervals": {"t": rule}});
        let body = json!({"query": query, "_source": false, "sort": ["n"], "highlight": {"fields": {"*": {}}}});
        let path = format!("/{name}/_search");
        let answer = ok("POST", &path, Some(&body.to_string())).await;
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let marked: Vec<&Value> = hits.map(|hit| &hit["highlight"]).collect();
        let path = format!("/{name}/_validate/query?explain=true");
        let answer = ok("POST", &path, Some(&json!({ "query": query }).to_string())).await;
        let explained = answer["explanations"][0]["explanation"].as_str().unwrap();
        // OpenSearch adds a clause that keeps the documents of nested objects out.
        let explained = explained
            .split(" #")
            .next()
            .unwrap()
            .trim_start_matches('+');
        all.insert(
            rule.to_string().replace('"', ""),
            json!([explained, marked]),
        );
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// The score of a document, explained.
#[rstest]
#[case::matching("11")]
#[case::other("4")]
#[tokio::test]
async fn explained(#[case] id: &str) {
    // Without nested objects, for which OpenSearch adds a clause to each query.
    let name = unique_name("intervals-explained");
    put_index(&name, Some(&json!({"settings": {"number_of_shards": 1}}))).await;
    for id in ["4", "11"] {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let source = json!({"t": TEXTS[id.parse::<usize>().unwrap()]});
        call("PUT", &path, Some(&source.to_string())).await;
    }
    let body = json!({"query": {"intervals": {"t": with(text("my food"), &json!({"boost": 2}))}}});
    let path = format!("/{name}/_explain/{id}");
    let answer = ok("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&name).await;
    with_settings!({snapshot_suffix => id}, { assert_json_snapshot!(answer["explanation"]); });
}

/// In a `nested` query, a `bool`, and a `constant_score`.
#[tokio::test]
async fn inside_other_queries() {
    let name = texts().await;
    let cold = json!({"intervals": {"t": text("cold porridge")}});
    let inside =
        json!({"intervals": {"o.t": text_with("cold porridge", &json!({"ordered": true}))}});
    let queries = [
        json!({"nested": {"path": "o", "query": inside}}),
        json!({"bool": {"must": [cold], "must_not": [{"intervals": {"t": text("my food")}}]}}),
        json!({"bool": {"filter": [cold], "should": [cold, {"term": {"n": 1}}]}}),
        json!({"constant_score": {"filter": cold}}),
    ];
    let mut all = Vec::new();
    for query in queries {
        all.push(found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}
