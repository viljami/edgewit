//! `terms` with its values in documents, as OpenSearch 3.10.1 answers it (ADR 0251).
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms/#terms-lookup>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
};

/// The index that is searched, and that with the values.
struct Indices {
    searched: String,
    values: String,
}

impl Indices {
    async fn new() -> Self {
        let name = unique_name("terms-lookup");
        // As long in every run, as errors say in which column they are.
        let (searched, values) = (format!("{name:x<60}-s"), format!("{name:x<60}-v"));
        let settings = json!({"number_of_shards": 1});
        let properties = json!({
            "k": {"type": "keyword"}, "n": {"type": "integer"}, "t": {"type": "text"}, "b": {"type": "boolean"},
        });
        let index = json!({"settings": settings, "mappings": {"properties": properties}});
        put_index(&searched, Some(&index)).await;
        let mut lines = String::new();
        for (id, key) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let document = json!({"k": key, "n": id + 1, "t": key, "b": id % 2 == 1});
            writeln!(
                lines,
                "{}\n{document}",
                json!({"index": {"_id": id.to_string()}})
            )
            .unwrap();
        }
        ok(
            "POST",
            &format!("/{searched}/_bulk?refresh=true"),
            Some(&lines),
        )
        .await;

        let mappings = json!({"dynamic": false, "properties": {
            "l": {"type": "keyword"}, "stored": {"type": "keyword", "store": true},
        }});
        let index = json!({"settings": {"number_of_shards": 2}, "mappings": mappings});
        put_index(&values, Some(&index)).await;
        let first = json!({
            "l": ["a", "c"], "n": [1, "2", 3.0], "o": {"p": "b"}, "os": [{"p": "a"}, {"p": ["b", "c"]}], "nul": null,
            "some": ["a", null, "b"], "f": 1.5, "t": true, "lists": [["a", ["b"]], {"q": "c"}], "e": [],
            "a.b": {"c": "a"}, "a": {"b": {"c": "b"}, "b.c": "c"}, "stored": ["a", "b"],
        });
        for (path, document) in [
            ("1", first),
            ("2", json!({"l": "d"})),
            ("r?routing=z", json!({"l": "b"})),
        ] {
            let path = format!("/{values}/_doc/{path}");
            let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
            assert_eq!(status, 201, "{answer}");
        }
        ok("POST", &format!("/{values}/_refresh"), None).await;
        Self { searched, values }
    }

    /// What each of `queries` finds, by the text of the query. `V` stands for the index with the values.
    async fn compared(&self, queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
        let mut all = Map::new();
        for query in queries {
            let shown = query["terms"].to_string().replace('"', "");
            let text = query
                .to_string()
                .replace("\"V", &format!("\"{}", self.values));
            let query = serde_json::from_str(&text).unwrap();
            let answer = found(&self.searched, &query).await.to_string();
            let answer = answer.replace(&self.values, "V").replace('"', "");
            all.insert(shown, answer.into());
        }
        all
    }

    async fn delete(&self) {
        delete_index_quietly(&self.searched).await;
        delete_index_quietly(&self.values).await;
    }
}

/// `terms` for the keyword, with the lookup `params`.
fn terms(params: &Value) -> Value {
    json!({"terms": {"k": params}})
}

/// The lookup of `l` in the first document, with the parameters of `more` in their place.
fn first(more: &Value) -> Value {
    with(json!({"index": "V", "id": "1", "path": "l"}), more)
}

/// The lookup of `l` in every document, with the parameters of `more` in their place.
fn all(more: &Value) -> Value {
    with(
        json!({"index": "V", "path": "l", "query": {"match_all": {}}}),
        more,
    )
}

fn with(mut lookup: Value, more: &Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        lookup[name] = value.clone();
    }
    lookup
}

#[tokio::test]
async fn paths() {
    let paths = [
        "l",
        "o.p",
        "os.p",
        "nul",
        "some",
        "f",
        "t",
        "lists",
        "lists.q",
        "a.b.c",
        "e",
        "none",
        "",
        "o",
        "n",
        "os",
        "l.keyword",
        "o.",
        "..",
        ".l",
        "l.",
    ];
    let mut queries = Vec::new();
    for path in paths {
        queries.push(terms(&first(&json!({ "path": path }))));
        queries.push(terms(&all(&json!({ "path": path }))));
    }
    for (field, path) in [
        ("n", "n"),
        ("n", "l"),
        ("n", "f"),
        ("b", "t"),
        ("t", "l"),
        ("none", "l"),
    ] {
        queries.push(json!({"terms": {field: first(&json!({"path": path}))}}));
    }
    let indices = Indices::new().await;
    let answers = indices.compared(queries).await;
    indices.delete().await;
    assert_json_snapshot!(answers);
}

#[tokio::test]
async fn documents() {
    let mut queries: Vec<Value> = [
        json!({"id": "2"}),
        json!({"id": 1}),
        json!({"id": "none"}),
        json!({"id": ""}),
        json!({"id": "r"}),
        json!({"id": "r", "routing": "z"}),
        json!({"index": "none"}),
        json!({"index": "V*"}),
        json!({"index": "V,none"}),
        json!({"path": "stored", "store": true}),
        json!({"path": "stored", "store": "false"}),
        json!({"store": "x"}),
        json!({"store": 1}),
    ]
    .iter()
    .map(|more| terms(&first(more)))
    .collect();
    let by_query = [
        json!({}),
        json!({"query": {"term": {"l": "a"}}}),
        json!({"query": {"term": {"_id": "2"}}}),
        json!({"query": {"term": {"l": "zz"}}}),
        json!({"query": {"terms": {"l": {"index": "V", "id": "2", "path": "l"}}}}),
        json!({"query": {"terms": {"l": {"index": "V", "path": "l", "query": {"term": {"l": "c"}}}}}}),
        json!({"query": {"bool": {"must_not": {"terms": {"l": {"index": "V", "id": "2", "path": "l"}}}}}}),
        json!({"index": "none"}),
        json!({"index": "V*"}),
        json!({"index": "V,none"}),
        json!({"routing": "z", "query": {"ids": {"values": ["r"]}}}),
        json!({"path": "stored", "store": true}),
    ];
    queries.extend(by_query.iter().map(|more| terms(&all(more))));
    let indices = Indices::new().await;
    let answers = indices.compared(queries).await;
    indices.delete().await;
    assert_json_snapshot!(answers);
}

#[tokio::test]
async fn parameters() {
    let queries = [
        terms(&json!({"index": "V", "id": "1"})),
        terms(&json!({"index": "V", "path": "l"})),
        terms(&json!({"id": "1", "path": "l"})),
        terms(&json!({"query": {"match_all": {}}})),
        terms(&json!({})),
        terms(&json!(null)),
        terms(&json!("a")),
        terms(&json!(1)),
        terms(&first(&json!({"foo": 1}))),
        terms(&first(&json!({"index": ["V"]}))),
        terms(&first(&json!({"path": null}))),
        terms(&first(&json!({"id": null}))),
        terms(&first(&json!({"routing": 1}))),
        terms(&first(&json!({"query": {"match_all": {}}}))),
        terms(&all(&json!({"query": null}))),
        terms(&all(&json!({"query": []}))),
        terms(&all(&json!({"query": {}}))),
        terms(&all(&json!({"query": {"none": {}}}))),
        terms(&all(
            &json!({"query": {"term": {"l": {"value": "a", "none": 1}}}}),
        )),
        json!({"terms": {"k": first(&json!({})), "boost": 2}}),
        json!({"terms": {"k": first(&json!({})), "_name": "x"}}),
        json!({"terms": {"k": first(&json!({})), "z": ["a"]}}),
        json!({"terms": {"k": first(&json!({})), "z": first(&json!({}))}}),
        json!({"terms": {"k": ["a"], "z": first(&json!({}))}}),
        json!({"terms": {"k": first(&json!({})), "value_type": "default"}}),
        json!({"terms": {"k": ["a"], "value_type": "default"}}),
        json!({"terms": {"k": ["a"], "value_type": "x"}}),
    ];
    let indices = Indices::new().await;
    let answers = indices.compared(queries).await;
    indices.delete().await;
    assert_json_snapshot!(answers);
}

/// Every place in a search that takes a query, and the other requests that do.
#[tokio::test]
async fn everywhere_in_a_request() {
    let indices = Indices::new().await;
    let (searched, values) = (&indices.searched, &indices.values);
    let query = terms(&json!({"index": values, "id": "1", "path": "l"}));
    let mut answers = Map::new();
    for (what, body, shown) in [
        (
            "must_not",
            json!({"query": {"bool": {"must_not": query}}}),
            "/hits/total",
        ),
        ("post_filter", json!({"post_filter": query}), "/hits/total"),
        (
            "filter",
            json!({"aggs": {"f": {"filter": query}}}),
            "/aggregations/f/doc_count",
        ),
    ] {
        let answer = ok(
            "POST",
            &format!("/{searched}/_search"),
            Some(&body.to_string()),
        )
        .await;
        answers.insert(what.to_owned(), answer.pointer(shown).unwrap().clone());
    }
    let body = json!({"query": query}).to_string();
    let count = ok("POST", &format!("/{searched}/_count"), Some(&body)).await;
    answers.insert("_count".to_owned(), count["count"].clone());
    let path = format!("/{searched}/_validate/query?explain=true");
    let valid = ok("POST", &path, Some(&body)).await;
    answers.insert(
        "_validate".to_owned(),
        valid["explanations"][0]["explanation"].clone(),
    );
    let none =
        json!({"query": terms(&json!({"index": "none", "id": "1", "path": "l"}))}).to_string();
    let (status, answer) = call("POST", &path, Some(&none)).await;
    answers.insert(
        "_validate without the index".to_owned(),
        json!([status.as_u16(), answer["error"]["reason"]]),
    );
    let none = json!({"query": {"bool": {"filter": json!({"terms": {"k": {"index": "none", "id": "1", "path": "l"}}})}}}).to_string();
    let (status, answer) = call("POST", &format!("/{searched}/_search"), Some(&none)).await;
    answers.insert(
        "filter without the index".to_owned(),
        json!([status.as_u16(), answer["error"]["reason"]]),
    );
    let explained = ok("POST", &format!("/{searched}/_explain/0"), Some(&body)).await;
    answers.insert("_explain".to_owned(), explained["explanation"].clone());
    let lines =
        format!("{{\"index\":\"{searched}\"}}\n{body}\n{{\"index\":\"{searched}\"}}\n{none}\n");
    let several = ok("POST", "/_msearch", Some(&lines)).await;
    answers.insert(
        "_msearch".to_owned(),
        json!([
            several["responses"][0]["hits"]["total"],
            several["responses"][1]["error"]["reason"],
        ]),
    );
    let path = format!("/{searched}/_delete_by_query?refresh=true");
    let deleted = ok("POST", &path, Some(&body)).await;
    answers.insert("_delete_by_query".to_owned(), deleted["deleted"].clone());
    indices.delete().await;
    assert_json_snapshot!(answers);
}
