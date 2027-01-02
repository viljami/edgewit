//! What an explanation says of each clause of a `bool` and of the objects of a `nested` query, and why a document does
//! not match.

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of five documents, in the order of their ids.
async fn documents(properties: &Value, with_objects: bool) -> String {
    let index = unique_name("explained-clauses");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    put_index(&index, Some(&body)).await;
    let objects = [
        json!([
            {"t": "a b", "k": "x", "n": 1, "p": [{"t": "z z"}, {"t": "z y"}]},
            {"t": "a c c", "k": "x", "n": 2},
            {"t": "a", "k": "y", "n": 3},
        ]),
        json!([{"t": "c", "k": "x", "n": 4}]),
    ];
    let mut documents = [
        json!({"t": "a b", "u": "a x", "k": "x", "n": 0, "f": 2}),
        json!({"t": "a c", "u": "c", "k": "x", "n": 1}),
        json!({"t": "b c", "u": "b", "k": "x", "n": 2}),
        json!({"t": "zz", "k": "q", "n": 50}),
        json!({"k": "w"}),
    ];
    if with_objects {
        for (document, objects) in documents.iter_mut().zip(objects) {
            document["o"] = objects;
        }
    }
    let lines = documents.iter().enumerate().map(|(id, document)| {
        let action = json!({"index": {"_id": id.to_string()}});
        format!("{action}\n{document}\n")
    });
    let lines: Vec<String> = lines.collect();
    let path = format!("/{index}/_bulk?refresh=true");
    ok("POST", &path, Some(&lines.concat())).await;
    index
}

fn fields() -> Value {
    json!({
        "t": {"type": "text"}, "u": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
        "f": {"type": "rank_feature"},
    })
}

fn nested_fields() -> Value {
    let mut fields = fields();
    fields["o"] = json!({"type": "nested", "properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
        "p": {"type": "nested", "properties": {"t": {"type": "text"}}},
    }});
    fields
}

/// `description` without numbers of documents, which the two count in their own ways.
fn stable(description: &str) -> String {
    let (start, end) = match description.find(" in range from ") {
        Some(at) => (at, description.find(", using").unwrap()),
        None => match description.rfind(" in ") {
            Some(at) if description.starts_with("weight(") => {
                (at, at + description[at..].find(')').unwrap())
            }
            _ => return description.to_owned(),
        },
    };
    format!("{}{}", &description[..start], &description[end..])
}

/// A line for each part of `explanation`, but for those of the score of a word.
fn lines(explanation: &Value, depth: usize, out: &mut Vec<String>) {
    let description = explanation["description"].as_str().unwrap();
    let (description, id) = description
        .split_once(" match id ")
        .map_or((description, ""), |(said, _)| (said, " match id"));
    let indent = "  ".repeat(depth);
    let value = &explanation["value"];
    out.push(format!("{indent}{value} {}{id}", stable(description)));
    if !description.starts_with("score(") {
        for detail in explanation["details"].as_array().unwrap() {
            lines(detail, depth + 1, out);
        }
    }
}

async fn explained(index: &str, queries: &[(String, Value)], ids: &[&str]) -> Value {
    let mut all = Map::new();
    for (name, query) in queries {
        for id in ids {
            let body = json!({"query": query}).to_string();
            let path = format!("/{index}/_explain/{id}");
            let answer = ok("POST", &path, Some(&body)).await;
            let mut shown = Vec::new();
            lines(&answer["explanation"], 0, &mut shown);
            all.insert(format!("{name}, {id}"), json!(shown));
        }
    }
    all.into()
}

/// Queries that the document 0 matches, each in a `bool` in several places.
fn clauses() -> Vec<(&'static str, Value)> {
    vec![
        ("keyword", json!({"term": {"k": "x"}})),
        (
            "boosted",
            json!({"term": {"k": {"value": "x", "boost": 2}}}),
        ),
        ("number", json!({"term": {"n": 0}})),
        ("keywords", json!({"terms": {"k": ["x", "y"]}})),
        ("numbers", json!({"terms": {"n": [0, 1]}})),
        ("range", json!({"range": {"n": {"gte": 0, "lt": 5}}})),
        ("keyword range", json!({"range": {"k": {"gte": "x"}}})),
        ("exists", json!({"exists": {"field": "n"}})),
        ("prefix", json!({"prefix": {"k": "x"}})),
        (
            "constant",
            json!({"constant_score": {"filter": {"match": {"t": "a"}}, "boost": 2}}),
        ),
        ("phrase", json!({"match_phrase": {"t": "a b"}})),
        ("feature", json!({"rank_feature": {"field": "f"}})),
        (
            "function",
            json!({"function_score": {"query": {"term": {"k": "x"}}, "weight": 2}}),
        ),
        ("string", json!({"query_string": {"query": "t:a AND k:x"}})),
        ("words", json!({"match": {"t": "a b"}})),
        (
            "filter",
            json!({"bool": {"filter": [{"term": {"k": "x"}}]}}),
        ),
        (
            "several",
            json!({"bool": {"must": [{"term": {"k": "x"}}, {"term": {"n": 0}}]}}),
        ),
    ]
}

#[tokio::test]
async fn a_clause_is_called_by_its_query() {
    let index = documents(&fields(), false).await;
    let word = json!({"match": {"t": "b"}});
    let mut queries = Vec::new();
    for (name, clause) in clauses() {
        let constant = json!({"constant_score": {"filter": clause}});
        // OpenSearch shows these with an object's address, and with a number that it computes.
        if !matches!(name, "function" | "feature") {
            queries.push((format!("{name} is constant"), constant));
        }
        queries.extend([
            (
                format!("{name} scores"),
                json!({"bool": {"must": [word, clause]}}),
            ),
            (
                format!("{name} filters"),
                json!({"bool": {"must": [word], "filter": [clause]}}),
            ),
        ]);
    }
    assert_json_snapshot!(explained(&index, &queries, &["0"]).await);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_bool_shows_its_filters() {
    let index = documents(&fields(), false).await;
    let [a, b, zz] = ["a", "b", "zz"].map(|word| json!({"match": {"t": word}}));
    let (x, zero) = (json!({"term": {"k": "x"}}), json!({"term": {"n": 0}}));
    let other = json!({"term": {"k": "w"}});
    let every = json!({"match_all": {}});
    let inner = json!({"bool": {"must": [b], "filter": [x], "boost": 2}});
    let two_of = json!({"bool": {"should": [x, zero, b], "minimum_should_match": 2}});
    let queries = [
        ("one filter", json!({"filter": [x], "boost": 2})),
        ("two filters", json!({"filter": [x, zero], "boost": 2})),
        ("twice", json!({"must": [a], "filter": [x, x]})),
        ("also scored", json!({"must": [a], "filter": [a]})),
        (
            "nothing else",
            json!({"must": [every], "filter": [x], "boost": 3}),
        ),
        ("no condition", json!({"must": [a], "filter": [every]})),
        ("only refused", json!({"must_not": [other]})),
        (
            "refused inside",
            json!({"must": [a, {"bool": {"must_not": [other]}}]}),
        ),
        ("boosted", json!({"must": [a], "filter": [x], "boost": 2})),
        ("boosted inside", json!({"should": [a, inner]})),
        ("two of three", json!({"must": [a], "filter": [two_of]})),
        ("optional", json!({"should": [zz], "filter": [x]})),
    ];
    let queries = queries.map(|(name, bool)| (name.to_owned(), json!({"bool": bool})));
    assert_json_snapshot!(explained(&index, &queries, &["0"]).await);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn clauses_that_fail_are_named() {
    let index = documents(&fields(), false).await;
    let [a, zz] = ["a", "zz"].map(|word| json!({"match": {"t": word}}));
    let [x, q] = ["x", "q"].map(|word| json!({"term": {"k": word}}));
    let high = json!({"range": {"n": {"gt": 7}}});
    let both = json!({"match": {"t": {"query": "a zz", "operator": "and"}}});
    let either = json!({"bool": {"should": [q, zz]}});
    let queries = [
        ("must", json!({"bool": {"must": [a, q], "boost": 2}})),
        ("filter", json!({"bool": {"must": [a], "filter": [q, x]}})),
        ("must not", json!({"bool": {"must": [a], "must_not": [x]}})),
        ("only must not", json!({"bool": {"must_not": [x]}})),
        ("should", json!({"bool": {"should": [zz, q]}})),
        (
            "too few",
            json!({"bool": {"should": [a, zz, q], "minimum_should_match": 2}}),
        ),
        ("one filter", json!({"bool": {"filter": [q]}})),
        (
            "nothing else",
            json!({"bool": {"must": [{"match_all": {}}], "filter": [q]}}),
        ),
        (
            "inside",
            json!({"bool": {"must": [{"bool": {"must": [a, zz]}}, x]}}),
        ),
        ("either inside", json!({"bool": {"must": [either, x]}})),
        (
            "either filters",
            json!({"bool": {"must": [a], "filter": [either]}}),
        ),
        (
            "optional",
            json!({"bool": {"should": [zz], "filter": [x, q]}}),
        ),
        (
            "range",
            json!({"bool": {"must": [a, high], "filter": [high]}}),
        ),
        ("all words", both.clone()),
        ("all words inside", json!({"bool": {"must": [both, x]}})),
        ("any word", json!({"match": {"t": "zz yy"}})),
        (
            "constant",
            json!({"constant_score": {"filter": {"bool": {"must": [a, q]}}}}),
        ),
    ];
    let queries = queries.map(|(name, query)| (name.to_owned(), query));
    assert_json_snapshot!(explained(&index, &queries, &["0"]).await);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_nested_query_shows_the_object_that_decides() {
    let index = documents(&nested_fields(), true).await;
    let [a, either] = ["a", "a c"].map(|words| json!({"match": {"o.t": words}}));
    let x = json!({"term": {"o.k": "x"}});
    let every = json!({"match_all": {}});
    let nested = |query: &Value, more: &Value| {
        let mut nested = json!({"path": "o", "query": query});
        for (name, value) in more.as_object().unwrap() {
            nested[name] = value.clone();
        }
        json!({"nested": nested})
    };
    let plain = nested(&a, &json!({}));
    let word = json!({"match": {"t": "a"}});
    let mut queries: Vec<(String, Value)> = ["avg", "sum", "min", "max", "none"]
        .into_iter()
        .map(|mode| {
            (
                mode.to_owned(),
                nested(&either, &json!({"score_mode": mode})),
            )
        })
        .collect();
    let others = [
        ("boosted", nested(&a, &json!({"boost": 2}))),
        ("constant", nested(&x, &json!({"boost": 3}))),
        ("every object", nested(&every, &json!({}))),
        (
            "a bool",
            nested(&json!({"bool": {"must": [a], "filter": [x]}}), &json!({})),
        ),
        (
            "deep",
            json!({"nested": {"path": "o.p", "query": {"match": {"o.p.t": "z"}}}}),
        ),
        ("a clause", json!({"bool": {"must": [word, plain]}})),
        (
            "a filter",
            json!({"bool": {"must": [word], "filter": [plain]}}),
        ),
    ];
    queries.extend(others.map(|(name, query)| (name.to_owned(), query)));
    assert_json_snapshot!(explained(&index, &queries, &["0", "1"]).await);
    delete_index_quietly(&index).await;
}
