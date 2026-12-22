//! `index: false` and `doc_values: false`: how a field can still be searched, sorted and aggregated.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/index-parameter/>
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/doc-values/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A field type with its two values, the first one lower.
type Typed = (&'static str, Value, Value);

fn keyword() -> Typed {
    ("keyword", json!("abc"), json!("abd"))
}
fn long() -> Typed {
    ("long", json!(5), json!(7))
}
fn double() -> Typed {
    ("double", json!(1.5), json!(2.5))
}
fn date() -> Typed {
    ("date", json!("2024-01-01"), json!("2024-01-02"))
}
fn boolean() -> Typed {
    ("boolean", json!(false), json!(true))
}
fn ip() -> Typed {
    ("ip", json!("1.2.3.4"), json!("5.6.7.8"))
}
fn text() -> Typed {
    ("text", json!("quick fox"), json!("quick dog"))
}

/// An index with a field `f` of `typed`'s type and the parameters `with`, its values in the documents `low` and
/// `high`.
async fn index((kind, low, high): &Typed, with: &Value) -> String {
    let name = unique_name("index-false");
    let mut field = with.clone();
    field["type"] = json!(kind);
    let body = json!({"mappings": {"properties": {"f": field}}});
    let created = put_index(&name, Some(&body)).await;
    assert_eq!(created.status(), 200);
    for (id, value) in [("low", low), ("high", high)] {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let body = json!({ "f": value }).to_string();
        assert_eq!(call("PUT", &path, Some(&body)).await.0, 201);
    }
    name
}

/// What a search answers: the ids it finds with their scores, best first and then by name, or the type and reason of
/// its root cause.
async fn answer(index: &str, body: &Value) -> Result<Vec<(String, f64)>, (String, String)> {
    let path = format!("/{index}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    if status == 200 {
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let mut found: Vec<(String, f64)> = hits
            .iter()
            .map(|hit| {
                let id = hit["_id"].as_str().unwrap().to_owned();
                (id, hit["_score"].as_f64().unwrap_or_default())
            })
            .collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return Ok(found);
    }
    assert_eq!(status, 400, "{answer}");
    let cause = &answer["error"]["root_cause"][0];
    let part = |name: &str| cause[name].as_str().unwrap().to_owned();
    Err((part("type"), part("reason")))
}

/// Queries that name the field `f` and look for its value `low`.
fn queries(kind: &str, low: &Value) -> Vec<Value> {
    let mut queries = vec![
        json!({"term": {"f": low}}),
        json!({"terms": {"f": [low]}}),
        json!({"match": {"f": low}}),
        json!({"multi_match": {"query": low, "fields": ["f"]}}),
    ];
    if kind != "boolean" {
        queries.push(json!({"range": {"f": {"gte": low, "lte": low}}}));
    }
    if kind == "keyword" {
        queries.extend([
            json!({"prefix": {"f": "abc"}}),
            json!({"wildcard": {"f": "*bc"}}),
            json!({"regexp": {"f": "ab[c]"}}),
            json!({"fuzzy": {"f": {"value": "abcc", "prefix_length": 3}}}),
        ]);
    }
    let text = low.as_str().map_or_else(|| low.to_string(), str::to_owned);
    let string = format!("\"{text}\"");
    queries.push(json!({"query_string": {"query": string, "default_field": "f"}}));
    queries
}

#[rstest]
#[case(keyword())]
#[case(long())]
#[case(double())]
#[case(date())]
#[case(boolean())]
#[case(ip())]
#[tokio::test]
async fn a_field_with_only_doc_values_is_searched_through_them(#[case] typed: Typed) {
    let name = index(&typed, &json!({"index": false})).await;

    let mut found = Vec::new();
    for query in queries(typed.0, &typed.1) {
        found.push((answer(&name, &json!({"query": query})).await, query));
    }
    let exists = answer(&name, &json!({"query": {"exists": {"field": "f"}}})).await;

    delete_index_quietly(&name).await;
    for (answer, query) in found {
        assert_eq!(answer, Ok(vec![("low".to_owned(), 1.0)]), "{query}");
    }
    assert_eq!(exists.unwrap().len(), 2);
}

#[rstest]
#[case(keyword())]
#[case(long())]
#[case(double())]
#[case(date())]
#[case(boolean())]
#[case(ip())]
#[tokio::test]
async fn a_field_without_index_and_doc_values_is_not_searched(#[case] typed: Typed) {
    let name = index(&typed, &json!({"index": false, "doc_values": false})).await;

    let mut refusals = Vec::new();
    for query in queries(typed.0, &typed.1) {
        // A range of dates is an answer without hits instead (below).
        if typed.0 == "date" && !query["range"].is_null() {
            continue;
        }
        refusals.push((answer(&name, &json!({"query": query})).await, query));
    }
    let text = typed
        .1
        .as_str()
        .map_or_else(|| typed.1.to_string(), str::to_owned);
    let mut nothing = Vec::new();
    if typed.0 == "date" {
        let query = json!({"range": {"f": {"gte": typed.1, "lte": typed.1}}});
        nothing.push((answer(&name, &json!({"query": query})).await, query));
    }
    for query in [
        json!({"range": {"f": {}}}),
        json!({"exists": {"field": "f"}}),
        json!({"query_string": {"query": "_exists_:f"}}),
        json!({"query_string": {"query": format!("f:\"{text}\"")}}),
        json!({"multi_match": {"query": text, "fields": ["f"], "lenient": true}}),
        json!({"terms": {"f": []}}),
    ] {
        nothing.push((answer(&name, &json!({"query": query})).await, query));
    }

    delete_index_quietly(&name).await;
    let refusal = (
        "query_shard_exception".to_owned(),
        "failed to create query: Cannot search on field [f] since it is both not indexed, and does not have doc_values \
         enabled."
            .to_owned(),
    );
    for (answer, query) in refusals {
        assert_eq!(answer, Err(refusal.clone()), "{query}");
    }
    for (answer, query) in nothing {
        assert_eq!(answer, Ok(Vec::new()), "{query}");
    }
}

#[rstest]
#[case(keyword(), &["terms", "cardinality", "value_count"])]
#[case(long(), &["terms", "cardinality", "value_count", "max", "stats", "percentiles"])]
#[case(double(), &["terms", "cardinality", "value_count", "max", "stats", "percentiles"])]
#[case(date(), &["terms", "cardinality", "value_count", "max"])]
#[case(boolean(), &["terms", "cardinality", "value_count", "max"])]
#[case(ip(), &["terms", "cardinality", "value_count"])]
#[tokio::test]
async fn sorts_and_aggregations_need_doc_values(#[case] typed: Typed, #[case] aggs: &[&str]) {
    let with = index(&typed, &json!({"index": false})).await;
    let without = index(&typed, &json!({"doc_values": false})).await;
    let mut requests: Vec<Value> = aggs
        .iter()
        .map(|agg| json!({"aggs": {"a": {*agg: {"field": "f"}}}}))
        .collect();
    requests.push(json!({"sort": ["f"]}));
    requests.push(json!({"docvalue_fields": ["f"]}));
    requests.push(
        json!({"aggs": {"a": {"composite": {"sources": [{"s": {"terms": {"field": "f"}}}]}}}}),
    );

    let sorted = format!("/{with}/_search");
    let sorted = ok("POST", &sorted, Some(r#"{"sort": [{"f": "desc"}]}"#)).await;
    let mut answers = Vec::new();
    for request in requests {
        let fine = answer(&with, &request).await;
        answers.push((fine, answer(&without, &request).await, request));
    }
    let term = answer(&without, &json!({"query": {"term": {"f": typed.1}}})).await;

    delete_index_quietly(&with).await;
    delete_index_quietly(&without).await;
    assert_eq!(sorted["hits"]["hits"][0]["_id"], "high");
    let refusal = (
        "illegal_argument_exception".to_owned(),
        format!(
            "Can't load fielddata on [f] because fielddata is unsupported on fields of type [{}]. Use doc values \
             instead.",
            typed.0
        ),
    );
    for (fine, refused, request) in answers {
        assert_eq!(fine.unwrap().len(), 2, "{request}");
        assert_eq!(refused, Err(refusal.clone()), "{request}");
    }
    assert_eq!(term.unwrap()[0].0, "low");
}

#[rstest]
#[case::collapse(json!({"collapse": {"field": "f"}}), "cannot collapse on field `f` without `doc_values`")]
#[case::slice(json!({"slice": {"field": "f", "id": 0, "max": 2}}), "cannot load numeric doc values on f")]
#[tokio::test]
async fn collapse_and_slice_need_doc_values(#[case] request: Value, #[case] reason: &str) {
    let name = index(&long(), &json!({"doc_values": false})).await;
    let scroll = if request["slice"].is_null() {
        ""
    } else {
        "?scroll=1m"
    };

    let path = format!("/{name}/_search{scroll}");
    let (_, answer) = call("POST", &path, Some(&request.to_string())).await;

    delete_index_quietly(&name).await;
    assert_eq!(answer["error"]["root_cause"][0]["reason"], reason);
}

#[rstest]
#[case::term(json!({"term": {"f": "quick"}}), false)]
#[case::match_all_words(json!({"match": {"f": {"query": "quick fox", "operator": "and"}}}), false)]
#[case::match_any_word(json!({"match": {"f": "quick fox"}}), false)]
#[case::prefix(json!({"prefix": {"f": "qui"}}), false)]
#[case::fuzzy(json!({"fuzzy": {"f": "quik"}}), false)]
#[case::one_word_phrase(json!({"match_phrase": {"f": "quick"}}), false)]
#[case::in_a_bool(json!({"bool": {"should": [{"match_all": {}}, {"term": {"f": "quick"}}]}}), false)]
#[case::query_string(json!({"query_string": {"query": "quick", "default_field": "f"}}), false)]
#[case::phrase(json!({"match_phrase": {"f": "quick fox"}}), true)]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"f": "quick fo"}}), true)]
#[case::phrase_in_a_multi_match(
    json!({"multi_match": {"query": "quick fox", "fields": ["f"], "type": "phrase"}}),
    true
)]
#[tokio::test]
async fn a_text_field_without_an_index_is_not_searched(#[case] query: Value, #[case] phrase: bool) {
    let name = index(&text(), &json!({"index": false})).await;

    let refusal = answer(&name, &json!({"query": query})).await;

    delete_index_quietly(&name).await;
    let reason = if phrase {
        "failed to create query: field:[f] was indexed without position data; cannot run PhraseQuery"
    } else {
        "failed to create query: Cannot search on field [f] since it is not indexed."
    };
    assert_eq!(
        refusal,
        Err(("query_shard_exception".to_owned(), reason.to_owned()))
    );
}

#[tokio::test]
async fn a_text_field_without_an_index_is_still_read() {
    let name = index(&text(), &json!({"index": false})).await;

    let shown = format!("/{name}/_search?filter_path=hits.hits.fields");
    let request = r#"{"fields": ["f"], "sort": ["_doc"]}"#;
    let shown = ok("POST", &shown, Some(request)).await;
    let mut nothing = Vec::new();
    for query in [
        json!({"exists": {"field": "f"}}),
        json!({"match": {"f": {"query": "quick", "lenient": true}}}),
        json!({"match": {"f": ""}}),
        json!({"query_string": {"query": "quick"}}),
    ] {
        nothing.push(answer(&name, &json!({ "query": query })).await);
    }

    delete_index_quietly(&name).await;
    let fields = |value: &str| json!({"fields": {"f": [value]}});
    assert_eq!(
        shown["hits"]["hits"],
        json!([fields("quick fox"), fields("quick dog")])
    );
    assert_eq!(nothing, vec![Ok(Vec::new()); 4]);
}

#[tokio::test]
async fn field_caps_say_what_a_field_can() {
    let (a, b) = (unique_name("index-false"), unique_name("index-false"));
    let properties = |f: Value, g: Value| json!({"mappings": {"properties": {"f": f, "g": g}}});
    let kept = json!({"type": "long", "index": false});
    let neither = json!({"type": "long", "index": false, "doc_values": false});
    put_index(&a, Some(&properties(json!({"type": "long"}), kept.clone()))).await;
    put_index(&b, Some(&properties(neither, kept))).await;

    let caps = ok("GET", &format!("/{a},{b}/_field_caps?fields=f,g"), None).await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    assert_eq!(
        caps["fields"],
        json!({
            "f": {"long": {
                "type": "long", "searchable": false, "aggregatable": false,
                "non_searchable_indices": [b], "non_aggregatable_indices": [b],
            }},
            "g": {"long": {"type": "long", "searchable": false, "aggregatable": true}},
        })
    );
}

#[rstest]
#[case::index(json!({}), json!({"index": false}), "\n\tCannot update parameter [index] from [true] to [false]")]
#[case::back(json!({"index": false}), json!({}), "\n\tCannot update parameter [index] from [false] to [true]")]
#[case::doc_values(
    json!({}),
    json!({"doc_values": false}),
    "\n\tCannot update parameter [doc_values] from [true] to [false]"
)]
#[case::both(
    json!({}),
    json!({"index": false, "doc_values": false}),
    "\n\tCannot update parameter [index] from [true] to [false]\n\tCannot update parameter [doc_values] from [true] \
     to [false]"
)]
#[tokio::test]
async fn neither_changes_on_an_existing_field(
    #[case] before: Value,
    #[case] mut after: Value,
    #[case] changes: &str,
    #[values("keyword", "long")] kind: &str,
) {
    let typed = if kind == "long" { long() } else { keyword() };
    let name = index(&typed, &before).await;
    after["type"] = json!(kind);
    let body = json!({"properties": {"f": after}}).to_string();

    let refusal = refused("PUT", &format!("/{name}/_mapping"), Some(&body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        refusal,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("Mapper for [f] conflicts with existing mapper:{changes}")
        )
    );
}

#[tokio::test]
async fn an_object_that_is_not_enabled_is_only_kept() {
    let name = unique_name("index-false");
    let body = json!({"mappings": {"properties": {"o": {"type": "object", "enabled": false}}}});
    put_index(&name, Some(&body)).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    call("PUT", &path, Some(r#"{"o": {"a": "x"}}"#)).await;

    let mut found = Vec::new();
    for query in [
        json!({"exists": {"field": "o"}}),
        json!({"term": {"o.a": "x"}}),
        json!({"query_string": {"query": "o.a:x"}}),
    ] {
        found.push(answer(&name, &json!({ "query": query })).await);
    }
    let sort = answer(&name, &json!({"sort": ["o.a"]})).await;
    let kept = ok("GET", &format!("/{name}/_doc/1"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(found, vec![Ok(Vec::new()); 3]);
    assert_eq!(
        sort,
        Err((
            "query_shard_exception".to_owned(),
            "No mapping found for [o.a] in order to sort on".to_owned()
        ))
    );
    assert_eq!(kept["_source"], json!({"o": {"a": "x"}}));
}
