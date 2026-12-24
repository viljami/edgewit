//! What a search sees of the fields of `nested` objects (ADR 0241): inside `nested` those of the objects, outside of it
//! those that `include_in_parent` and `include_in_root` give to the document, as OpenSearch 3.10.1 has it.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/nested/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

fn name_of(name: &str) -> String {
    unique_name(&format!("nested-scope-{name}"))
}

/// Three documents: two with objects at `o`, and `2` without any.
async fn orders(name: &str) -> String {
    let index = name_of(name);
    let objects = json!({"type": "nested", "properties": {
        "k": {"type": "keyword"}, "al": {"type": "alias", "path": "o.k"},
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "n": {"type": "integer"}, "d": {"type": "date"}, "g": {"type": "geo_point"}, "ip": {"type": "ip"},
        "r": {"type": "integer_range"}, "rf": {"type": "rank_feature"}, "fo": {"type": "flat_object"},
        "w": {"type": "wildcard"}, "sh": {"type": "geo_shape"},
        "ob": {"properties": {"k": {"type": "keyword"}}}, "cp": {"type": "keyword", "copy_to": "c"},
        "in": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
    }});
    let own = json!({"k": {"type": "keyword"}, "c": {"type": "keyword"}, "n": {"type": "integer"},
        "ob": {"properties": {"k": {"type": "keyword"}, "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}}}},
        "o": objects});
    put_index(&index, Some(&json!({"mappings": {"properties": own}}))).await;
    let first = json!({"k": "a", "t": "red fox", "n": 5, "d": "2026-01-01", "g": [1, 2], "ip": "10.0.0.1",
        "r": {"gte": 1, "lte": 9}, "rf": 3, "fo": {"x": "y"}, "w": "wild", "sh": {"type": "Point", "coordinates": [1, 2]},
        "ob": {"k": "obj"}, "cp": "copied", "in": [{"k": "deep"}]});
    let documents = [
        json!({"k": "root", "n": 1, "o": [first, {"k": "b", "n": 7}], "ob": {"o": {"k": "a"}}}),
        json!({"k": "root", "o": [{"k": "a"}], "ob": {"k": "a"}}),
        json!({"k": "other"}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    index
}

/// The hits of `body`, each its id, its score or sort values, and its fields; or why it is refused.
async fn hits(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        return answer["error"]["root_cause"][0]["reason"].clone();
    };
    let shown = hits.iter().map(|hit| {
        let rest = ["sort", "_score", "fields", "highlight"].map(|part| hit[part].clone());
        let rest = rest.into_iter().filter(|part| !part.is_null());
        let id = std::iter::once(hit["_id"].clone());
        id.chain(rest).collect::<Value>()
    });
    shown.collect()
}

/// The answers to `queries` by their names.
async fn all_hits(index: &str, queries: Vec<(&str, Value)>) -> Value {
    let mut found = Map::new();
    for (name, query) in queries {
        let body = json!({"query": query, "sort": ["_score", "k", "_doc"], "track_scores": true});
        let mut shown = hits(index, &body).await;
        // The number of a document counts the objects in OpenSearch.
        for hit in shown.as_array_mut().into_iter().flatten() {
            hit[1] = hit[1][1].take();
        }
        found.insert(name.to_owned(), shown);
    }
    found.into()
}

#[tokio::test]
async fn clauses_on_fields_of_objects_find_no_document() {
    let index = orders("clauses").await;
    let several = |fields: &Value, kind: &str| json!({"multi_match": {"query": "a", "fields": fields, "type": kind}});
    let found = all_hits(
        &index,
        vec![
            ("term", json!({"term": {"o.k": "a"}})),
            ("terms", json!({"terms": {"o.k": ["a"]}})),
            ("alias", json!({"term": {"o.al": "a"}})),
            ("deeper", json!({"term": {"o.in.k": "deep"}})),
            ("object", json!({"term": {"o.ob.k": "obj"}})),
            ("copied to the document", json!({"term": {"c": "copied"}})),
            ("match", json!({"match": {"o.t": "red"}})),
            ("sub-field", json!({"term": {"o.t.raw": "red fox"}})),
            ("phrase", json!({"match_phrase": {"o.t": "red fox"}})),
            ("phrase prefix", json!({"match_phrase_prefix": {"o.t": "red f"}})),
            ("bool prefix", json!({"match_bool_prefix": {"o.t": "red f"}})),
            ("range", json!({"range": {"o.n": {"gte": 1}}})),
            ("dates", json!({"range": {"o.d": {"gte": "2020"}}})),
            ("prefix", json!({"prefix": {"o.k": "a"}})),
            ("wildcard", json!({"wildcard": {"o.w": "w*"}})),
            ("regexp", json!({"regexp": {"o.k": "a.*"}})),
            ("fuzzy", json!({"fuzzy": {"o.k": "a"}})),
            ("ip", json!({"term": {"o.ip": "10.0.0.0/8"}})),
            ("in a range", json!({"term": {"o.r": 5}})),
            ("flat", json!({"term": {"o.fo.x": "y"}})),
            ("feature", json!({"rank_feature": {"field": "o.rf"}})),
            ("distance", json!({"geo_distance": {"distance": "10km", "o.g": [1, 2]}})),
            (
                "shape",
                json!({"geo_shape": {"o.sh": {"shape": {"type": "Point", "coordinates": [1, 2]}}}}),
            ),
            (
                "terms set",
                json!({"terms_set": {"k": {"terms": ["root"], "minimum_should_match_field": "o.n"}}}),
            ),
            ("exists", json!({"exists": {"field": "o.k"}})),
            ("objects", json!({"exists": {"field": "o"}})),
            ("pattern", json!({"exists": {"field": "o.*"}})),
            ("object with objects", json!({"exists": {"field": "ob"}})),
            ("pattern of both", json!({"exists": {"field": "ob.*"}})),
            ("both", several(&json!(["o.k", "ob.k"]), "best_fields")),
            ("hidden ones", several(&json!(["o.k", "o.in.k"]), "best_fields")),
            ("summed", several(&json!(["o.k", "ob.k"]), "most_fields")),
            ("crossed", several(&json!(["o.k", "ob.k"]), "cross_fields")),
            ("named in a text", json!({"query_string": {"query": "o.k:a OR k:other"}})),
            ("any in a text", json!({"query_string": {"query": "red OR other"}})),
            ("simple text", json!({"simple_query_string": {"query": "red | other"}})),
            ("bad number", json!({"range": {"o.n": {"gte": "x"}}})),
            ("bad number of several", json!({"multi_match": {"query": "x", "fields": ["o.n", "k"]}})),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_json_snapshot!(found);
}

#[tokio::test]
async fn clauses_beside_those_on_objects_count() {
    let index = orders("beside").await;
    let hidden = json!({"term": {"o.k": "a"}});
    let own = json!({"term": {"k": "root"}});
    let nested = |query: Value| json!({"nested": {"path": "o", "query": query}});
    let scored =
        |functions: Value| json!({"function_score": {"query": own, "functions": functions}});
    let found = all_hits(
        &index,
        vec![
            ("not", json!({"bool": {"must_not": [hidden]}})),
            ("should", json!({"bool": {"should": [hidden, own]}})),
            ("best", json!({"dis_max": {"queries": [hidden, own]}})),
            ("constant", json!({"constant_score": {"filter": hidden}})),
            (
                "lowered",
                json!({"boosting": {"positive": {"match_all": {}}, "negative": hidden, "negative_boost": 0.5}}),
            ),
            ("by a number", scored(json!([{"field_value_factor": {"field": "o.n", "missing": 3}}]))),
            ("without a number", scored(json!([{"field_value_factor": {"field": "o.n"}}]))),
            ("decayed", scored(json!([{"gauss": {"o.n": {"origin": 0, "scale": 3}}}]))),
            ("by a filter", scored(json!([{"filter": hidden, "weight": 4}]))),
            ("nested", nested(hidden.clone())),
            ("nested, on the document", nested(own.clone())),
            ("nested, on deeper ones", nested(json!({"term": {"o.in.k": "deep"}}))),
            ("nested, not", nested(json!({"bool": {"must_not": [{"term": {"o.in.k": "deep"}}]}}))),
            ("nested, any", nested(json!({"query_string": {"query": "red"}}))),
            ("nested, with an object", nested(json!({"exists": {"field": "o.ob"}}))),
            (
                "nested and not",
                json!({"bool": {"filter": [nested(hidden.clone())], "must_not": [hidden, {"query_string": {"query": "o.k:a"}}]}}),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_json_snapshot!(found);
}

#[tokio::test]
async fn sorts_and_doc_values_read_none() {
    let index = orders("sorts").await;
    let inner = json!({"docvalue_fields": ["o.n", "n", "o.in.k"], "sort": [{"o.n": "desc"}], "_source": false});
    let mut found = Vec::new();
    for body in [
        json!({"sort": [{"o.n": "desc"}, "_id"]}),
        json!({"sort": [{"o.k": {"order": "asc", "missing": "m"}}, "_id"]}),
        json!({"sort": [{"o.n": {"order": "desc", "nested": {"path": "o"}}}, "_id"]}),
        json!({"sort": [{"_geo_distance": {"o.g": [0, 0]}}, "_id"]}),
        json!({"sort": "_id", "docvalue_fields": ["o.n", "o.k*", "n"], "_source": false}),
        json!({"sort": "_id", "fields": ["o.k", "o.in.k", "k"], "_source": false}),
        json!({"sort": "_id", "query": {"bool": {"should": [
            {"match": {"o.t": "red"}}, {"nested": {"path": "o", "query": {"match": {"o.t": "red"}}}}
        ]}}, "highlight": {"fields": {"o.t": {}}}}),
    ] {
        found.push(hits(&index, &body).await);
    }
    let query = json!({"nested": {"path": "o", "query": {"match_all": {}}, "inner_hits": inner}});
    let path = format!(
        "/{index}/_search?filter_path=hits.hits.inner_hits.o.hits.hits.fields,hits.hits.inner_hits.o.hits.hits.sort"
    );
    found.push(ok("POST", &path, Some(&json!({"query": query}).to_string())).await);
    delete_index_quietly(&index).await;
    assert_json_snapshot!(found);
}

#[tokio::test]
async fn aggregations_read_what_they_run_on() {
    let index = orders("aggregations").await;
    let on = |field: &str| json!({"terms": {"field": field}});
    let aggs = json!({
        "terms": on("o.k"), "alias": on("o.al"),
        "missing value": {"terms": {"field": "o.k", "missing": "z"}},
        "distinct": {"cardinality": {"field": "o.k"}},
        "count": {"value_count": {"field": "o.k"}},
        "stats": {"stats": {"field": "o.n"}},
        "missing": {"missing": {"field": "o.k"}},
        "filter": {"filter": {"term": {"o.k": "a"}}},
        "histogram": {"histogram": {"field": "o.n", "interval": 2}},
        "dates": {"date_histogram": {"field": "o.d", "calendar_interval": "year"}},
        "rare": {"rare_terms": {"field": "o.k"}},
        "pairs": {"multi_terms": {"terms": [{"field": "o.k"}, {"field": "k"}]}},
        "grid": {"geohash_grid": {"field": "o.g", "precision": 2}},
        "ranges": {"range": {"field": "o.n", "ranges": [{"from": 0}]}},
        "weighted": {"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "o.n"}}},
        "nested": {"nested": {"path": "o"}, "aggs": {
            "own": on("o.k"), "document's": on("k"), "deeper": on("o.in.k"),
            "back": {"reverse_nested": {}, "aggs": {"own": on("k"), "objects'": on("o.k")}},
        }},
    });
    let path = format!("/{index}/_search?size=0");
    let found = ok("POST", &path, Some(&json!({"aggs": aggs}).to_string())).await;
    delete_index_quietly(&index).await;
    assert_json_snapshot!(found["aggregations"]);
}

fn nested(params: &Value, more: &Value) -> Value {
    let mut field = json!({"type": "nested", "properties": {"k": {"type": "keyword"}}});
    let fields = more.as_object().unwrap().clone();
    field["properties"].as_object_mut().unwrap().extend(fields);
    let params = params.as_object().unwrap().clone();
    field.as_object_mut().unwrap().extend(params);
    field
}

#[tokio::test]
async fn parents_and_the_document_have_what_is_included() {
    let index = name_of("included");
    let (parent, root) = (
        json!({"include_in_parent": true}),
        json!({"include_in_root": true}),
    );
    let none = json!({});
    let b = nested(
        &parent,
        &json!({"n": {"type": "integer"}, "t": {"type": "text"}, "c": nested(&parent, &none), "d": nested(&root, &none)}),
    );
    let fields = json!({
        "a": nested(&none, &json!({"b": b})),
        "m": nested(&root, &json!({"b": nested(&parent, &json!({"n": {"type": "integer"}})), "e": nested(&none, &none)})),
    });
    put_index(&index, Some(&json!({"mappings": {"properties": fields}}))).await;
    let document = json!({
        "a": [{"k": "a", "b": [{"k": "ab", "n": 3, "t": "red fox", "c": {"k": "abc"}, "d": {"k": "abd"}}, {"k": "ab2"}]}, {"k": "a2"}],
        "m": {"k": "m", "b": [{"k": "mb", "n": 1}, {"k": "mb2", "n": 5}], "e": {"k": "me"}},
    });
    let path = format!("/{index}/_doc/1?refresh=true");
    call("PUT", &path, Some(&document.to_string())).await;
    let mut seen = Map::new();
    for field in [
        "a.k", "a.b.k", "a.b.t", "a.b.c.k", "a.b.d.k", "m.k", "m.b.k", "m.e.k",
    ] {
        let mut by = Vec::new();
        for scope in ["", "a", "a.b", "a.b.c", "a.b.d", "m", "m.b", "m.e"] {
            let exists = json!({"exists": {"field": field}});
            let query = match scope {
                "" => exists,
                path => json!({"nested": {"path": path, "query": exists}}),
            };
            let path = format!("/{index}/_count");
            if ok("POST", &path, Some(&json!({"query": query}).to_string())).await["count"] == 1 {
                by.push(if scope.is_empty() {
                    "the document"
                } else {
                    scope
                });
            }
        }
        seen.insert(field.to_owned(), json!(by));
    }
    let on = |field: &str| json!({"terms": {"field": field}});
    let aggs = json!({
        "own": on("m.b.k"), "sum": {"sum": {"field": "m.b.n"}},
        "a": {"nested": {"path": "a"}, "aggs": {
            "b": on("a.b.k"), "c": on("a.b.c.k"), "d": on("a.b.d.k"),
            "deeper": {"nested": {"path": "a.b"}, "aggs": {
                "c": on("a.b.c.k"), "back": {"reverse_nested": {"path": "a"}, "aggs": {"b": on("a.b.k")}}
            }},
        }},
    });
    let path = format!("/{index}/_search");
    let counted = ok(
        "POST",
        &path,
        Some(&json!({"aggs": aggs, "size": 0}).to_string()),
    )
    .await;
    let inner = json!({"docvalue_fields": ["a.b.k", "a.b.d.k"], "sort": [{"a.b.k": "desc"}], "_source": false});
    let query = json!({"nested": {"path": "a", "query": {"term": {"a.b.c.k": "abc"}}, "inner_hits": inner}});
    let body = json!({
        "query": query, "_source": false, "sort": [{"m.b.n": "desc"}],
        "docvalue_fields": ["a.k", "a.b.k", "a.b.d.k", "m.b.k", "m.e.k"],
    });
    let mut found = ok("POST", &path, Some(&body.to_string())).await;
    let mut hit = found["hits"]["hits"][0].take();
    let inner = hit["inner_hits"]["a"]["hits"]["hits"][0].take();
    delete_index_quietly(&index).await;
    assert_json_snapshot!(json!({
        "seen by": seen,
        "aggregations": counted["aggregations"],
        "document": [hit["sort"], hit["fields"]],
        "object": [inner["sort"], inner["fields"]],
    }));
}

/// The mapping of a field after `given`, and after `update`, each with why it was refused.
async fn mapped(given: &Value, update: &Value) -> Value {
    let index = name_of("mapped");
    let why = |answer: &Value| {
        let error = &answer["error"];
        json!([
            error["type"],
            error["reason"],
            error["root_cause"][0]["reason"]
        ])
    };
    let body = json!({"mappings": {"properties": {"a": given}}});
    let (status, answer) = call("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    if !status.is_success() {
        return why(&answer);
    }
    let path = format!("/{index}/_mapping");
    let mut shown = Vec::new();
    if !update.is_null() {
        let body = json!({"properties": {"a": update}});
        let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;
        shown.push(if status.is_success() {
            json!("updated")
        } else {
            why(&answer)
        });
    }
    let answer = ok("GET", &path, None).await;
    shown.push(answer[&index]["mappings"]["properties"]["a"].clone());
    delete_index_quietly(&index).await;
    json!(shown)
}

#[tokio::test]
async fn the_parameters_are_checked_and_shown() {
    let with = |params: Value| nested(&params, &json!({}));
    let object = json!({"properties": {"k": {"type": "keyword"}}});
    let (parent, root) = (
        json!({"include_in_parent": true}),
        json!({"include_in_root": true}),
    );
    let mut found = Vec::new();
    for (given, update) in [
        (
            with(json!({"include_in_parent": true, "include_in_root": true})),
            json!(null),
        ),
        (
            with(json!({"include_in_parent": "true", "include_in_root": "false"})),
            json!(null),
        ),
        (with(json!({"include_in_parent": "yes"})), json!(null)),
        (with(json!({"include_in_root": 1})), json!(null)),
        (with(json!({"include_in_root": null})), json!(null)),
        (
            json!({"type": "object", "include_in_parent": true}),
            json!(null),
        ),
        (
            json!({"type": "keyword", "include_in_root": true}),
            json!(null),
        ),
        (with(json!({})), with(parent.clone())),
        (with(parent.clone()), with(json!({}))),
        (with(json!({})), with(root)),
        (
            with(parent.clone()),
            nested(&parent, &json!({"z": {"type": "long"}})),
        ),
        (object.clone(), with(json!({}))),
        (with(json!({})), object),
    ] {
        found.push(mapped(&given, &update).await);
    }
    assert_json_snapshot!(found);
}
