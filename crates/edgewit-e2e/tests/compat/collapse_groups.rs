//! `collapse` over every kind of field it takes, with what else a search asks for, as OpenSearch 3.10.1 has it
//! (ADR 0242). <https://docs.opensearch.org/3.10/search-plugins/collapse-search/>

use insta::{assert_json_snapshot, with_settings};
use serde_json::{Map, Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Seven documents: `2` and `4` have no value in any of the fields but `n`, and `6` was written and deleted.
async fn documents() -> String {
    let name = unique_name("collapse-groups");
    let mappings = json!({"properties": {
        "k": {"type": "keyword"}, "al": {"type": "alias", "path": "k"}, "l": {"type": "long"},
        "dd": {"type": "double"}, "f": {"type": "float"}, "hf": {"type": "half_float"},
        "u": {"type": "unsigned_long"}, "s": {"type": "short"}, "t": {"type": "text"},
        "nd": {"type": "keyword", "doc_values": false}, "n": {"type": "integer"},
    }});
    put_index(&name, Some(&json!({"mappings": mappings}))).await;
    let big = 9_007_199_254_740_993_i64;
    let first = json!({"k": "a", "l": 5, "dd": 1.5, "f": 1.5, "hf": 1.5, "u": u64::MAX, "s": 2, "t": "red fox"});
    let all = [
        first.clone(),
        json!({"k": "a", "l": 5, "dd": 1.5, "f": 1.5, "hf": 1.5, "u": 3, "s": 2, "t": "red"}),
        json!({}),
        json!({"k": "b", "l": -5, "dd": -2.0, "f": 7, "hf": 2, "u": 3, "s": -1, "t": "fox"}),
        json!({}),
        json!({"k": "c", "l": big, "dd": 1e300, "f": 0, "hf": 0, "u": 0, "s": 0, "t": "red red fox"}),
        first,
    ];
    for (n, mut document) in all.into_iter().enumerate() {
        document["n"] = json!(n);
        let path = format!("/{name}/_doc/{n}?refresh=true");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    call("DELETE", &format!("/{name}/_doc/6?refresh=true"), None).await;
    name
}

/// What `body` finds in the index `name`, or why it is refused.
async fn found(name: &str, body: &Value) -> Value {
    let path = format!("/{name}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    let shown = if status == 200 {
        json!([answer["hits"], answer["aggregations"]])
    } else {
        let cause = &answer["error"]["root_cause"][0];
        json!([status.as_u16(), cause["type"], cause["reason"]])
    };
    serde_json::from_str(&shown.to_string().replace(name, "INDEX")).expect("JSON")
}

/// Compares what each of `bodies` finds with the snapshot of its name.
async fn compare(bodies: Vec<(&str, Value)>) {
    let name = documents().await;
    let mut all = Vec::new();
    for (what, body) in bodies {
        all.push((what, found(&name, &body).await));
    }
    delete_index_quietly(&name).await;
    for (what, shown) in all {
        with_settings!({snapshot_suffix => what}, { assert_json_snapshot!("collapse", shown); });
    }
}

#[tokio::test]
async fn each_value_has_one_hit() {
    let fields = [
        "k", "al", "l", "dd", "f", "hf", "u", "s", "n", "t", "nd", "gone",
    ];
    let name = documents().await;
    let mut all = Map::new();
    for field in fields {
        let body = json!({"collapse": {"field": field}, "sort": [{"n": "desc"}], "_source": false});
        let mut shown = found(&name, &body).await;
        if let Some(hits) = shown[0]["hits"].as_array() {
            shown = hits
                .iter()
                .map(|hit| json!([hit["_id"], hit["fields"]]))
                .collect();
        }
        all.insert(field.to_owned(), shown);
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn the_rest_of_the_search_works_on_the_groups() {
    let rest = [
        (
            "aggregations",
            json!({"aggs": {"k": {"terms": {"field": "k"}}, "n": {"avg": {"field": "n"}}}, "size": 1}),
        ),
        (
            "fields",
            json!({"fields": ["k", "l"], "docvalue_fields": ["s"]}),
        ),
        ("page", json!({"from": 1, "size": 2})),
        ("past_the_end", json!({"from": 9})),
        ("no_hits", json!({"size": 0})),
        ("no_total", json!({"size": 1, "track_total_hits": false})),
        (
            "post_filter",
            json!({"post_filter": {"range": {"n": {"lt": 4}}}}),
        ),
        (
            "versions",
            json!({"version": true, "highlight": {"fields": {"t": {}}}, "query": {"match": {"t": "red"}}}),
        ),
        ("by_the_field", json!({"sort": [{"k": "asc"}]})),
        ("by_the_field_backwards", json!({"sort": [{"k": "desc"}]})),
        (
            "after_a_value",
            json!({"sort": [{"k": "asc"}], "search_after": ["a"], "query": {"exists": {"field": "k"}}}),
        ),
        (
            "after_two",
            json!({"sort": [{"k": "asc"}, {"n": "asc"}], "search_after": ["a", 1]}),
        ),
        (
            "after_another",
            json!({"sort": [{"n": "asc"}], "search_after": [1]}),
        ),
        (
            "rescored",
            json!({"rescore": {"query": {"rescore_query": {"match_all": {}}}}, "sort": ["_score"]}),
        ),
    ];
    let bodies = rest.map(|(what, rest)| {
        let mut body =
            json!({"collapse": {"field": "k"}, "sort": [{"n": "desc"}], "_source": false});
        for (key, value) in rest.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        (what, body)
    });
    compare(bodies.into()).await;
}

#[tokio::test]
async fn hits_inside_a_group() {
    let inner = [
        (
            "two_of_them",
            json!([{"name": "x", "size": 1, "sort": ["n"]}, {"name": "y", "sort": [{"n": "desc"}], "_source": ["n"]}]),
        ),
        (
            "fields_inside",
            json!({"name": "x", "sort": ["n"], "docvalue_fields": ["l"], "fields": ["s"], "version": true,
                "seq_no_primary_term": true, "_source": false}),
        ),
        (
            "highlight_inside",
            json!({"name": "x", "sort": ["n"], "highlight": {"fields": {"t": {}}}, "_source": false}),
        ),
        (
            "collapse_inside",
            json!({"name": "x", "sort": [{"n": "desc"}], "collapse": {"field": "u"}, "_source": false}),
        ),
        (
            "page_inside",
            json!({"name": "x", "sort": ["n"], "from": 1, "size": 1, "_source": false}),
        ),
        ("unknown_inside", json!({"name": "x", "bogus": 1})),
    ];
    let bodies = inner.map(|(what, inner)| {
        let query = json!({"bool": {"should": [{"match": {"t": "red"}}, {"match_all": {}}]}});
        let body = json!({"collapse": {"field": "k", "inner_hits": inner}, "sort": ["n"], "size": 2,
            "_source": false, "query": query});
        (what, body)
    });
    compare(bodies.into()).await;
}
