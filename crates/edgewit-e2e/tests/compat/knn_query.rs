//! The `knn` query: the documents with the nearest vectors, among those that a filter lets through.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/k-nn/index/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// The parameters of a field `v` of 2 dimensions.
fn vectors(params: Value) -> Value {
    let mut field = json!({"type": "knn_vector", "dimension": 2});
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        field[name] = value;
    }
    field
}

/// `vectors` of a field `v`, with a `color` red, green and blue by turns, in one segment: `k` is of
/// each segment for one of OpenSearch's engines.
async fn index(prefix: &str, field: &Value, vectors: &[Value]) -> Transcript {
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "v": field,
            "color": {"type": "keyword"},
            "o": {"properties": {"v": {"type": "knn_vector", "dimension": 1}}},
        }},
    });
    let mut t = Transcript::create(prefix, &body).await;
    let colors = ["red", "green", "blue"].into_iter().cycle();
    let mut bulk = String::new();
    for (id, (vector, color)) in vectors.iter().zip(colors).enumerate() {
        let doc = json!({"v": vector, "color": color});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{doc}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

fn seven() -> Vec<Value> {
    [[1, 0], [1, 1], [2, 1], [0, 1], [-1, 0], [3, 0], [-4, -4]]
        .map(|vector| json!(vector))
        .to_vec()
}

/// What each search body finds, in order, with the scores to five decimals; or why nothing.
pub async fn found(t: &mut Transcript, bodies: Vec<Value>) -> Vec<String> {
    let mut lines = Vec::new();
    for body in bodies {
        let answer = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        let mut line = format!("{body} =>");
        if let Some(hits) = answer["hits"]["hits"].as_array() {
            write!(line, " {}:", answer["hits"]["total"]["value"]).unwrap();
            for hit in hits {
                let score = hit["_score"].as_f64().unwrap_or_default();
                write!(line, " {}:{score:.5}", hit["_id"].as_str().unwrap()).unwrap();
            }
        } else {
            let error = &answer["error"]["root_cause"][0];
            write!(
                line,
                " {} {}: {}",
                answer["status"],
                error["type"].as_str().unwrap(),
                error["reason"].as_str().unwrap()
            )
            .unwrap();
        }
        lines.push(line);
    }
    lines
}

/// A search for the vectors of `v` by `params`.
fn by(params: &Value) -> Value {
    json!({"query": {"knn": {"v": params}}})
}

/// The vectors nearest to [1, 0] in each space: all, two of them, and those within limits.
#[tokio::test]
async fn each_space_scores_and_limits() {
    let mut lines = Vec::new();
    for engine in ["faiss", "lucene"] {
        for (space, distance, score) in [
            ("l2", 2.0, 0.5),
            ("cosinesimil", 1.0, 0.75),
            ("innerproduct", 1.0, 2.0),
        ] {
            let field = vectors(json!({"space_type": space, "engine": engine}));
            let mut t = index("knn-space", &field, &seven()).await;
            let of = json!([1, 0]);
            let searches = vec![
                by(&json!({"vector": of, "k": 10})),
                by(&json!({"vector": of, "max_distance": distance})),
                by(&json!({"vector": of, "max_distance": 0})),
                by(&json!({"vector": of, "min_score": score})),
                by(&json!({"vector": of, "min_score": 1})),
            ];
            lines.push(format!("{engine} {space}"));
            lines.extend(found(&mut t, searches).await);
            t.finish().await;
        }
    }
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn each_type_of_number() {
    let mut lines = Vec::new();
    for (data_type, dimension, docs, of) in [
        (
            "half_float",
            2,
            json!([[0.1, 0.2], [100, 3.3]]),
            json!([0.1, 0.2]),
        ),
        ("byte", 2, json!([[-128, 127], [1, 1]]), json!([1, 2])),
        (
            "binary",
            16,
            json!([[7, 0], [-1, -1], [0, 0]]),
            json!([3, 0]),
        ),
        (
            "float",
            3,
            json!([[1e10, 0, 0], ["1", "2.5", 3], "AACAPwAAgD8AAIA/"]),
            json!([1, 2, 3]),
        ),
    ] {
        let field = vectors(json!({"data_type": data_type, "dimension": dimension}));
        let mut t = index("knn-type", &field, docs.as_array().unwrap()).await;
        lines.push(data_type.to_owned());
        lines.extend(found(&mut t, vec![by(&json!({"vector": of, "k": 10}))]).await);
        t.finish().await;
    }
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn a_filter_comes_before_the_nearest_and_other_clauses_after() {
    let of = json!([1, 0]);
    let blue = json!({"term": {"color": "blue"}});
    let nearest = json!({"knn": {"v": {"vector": of, "k": 2}}});
    let searches = vec![
        by(&json!({"vector": of, "k": 2, "filter": blue})),
        by(&json!({"vector": of, "k": 2, "filter": {"bool": {"must_not": [blue]}}})),
        by(&json!({"vector": of, "k": 2, "filter": {"term": {"color": "pink"}}})),
        by(&json!({"vector": of, "max_distance": 3, "filter": blue})),
        json!({"query": {"bool": {"must": [nearest], "filter": [blue]}}}),
        json!({"query": {"bool": {"must": [nearest], "filter": [{"terms": {"color": ["green", "red"]}}]}}}),
        json!({"query": {"bool": {"should": [nearest, blue]}}}),
        json!({"query": {"bool": {"must_not": [nearest]}}}),
        json!({"query": nearest, "post_filter": blue}),
        json!({"query": {"constant_score": {"filter": nearest, "boost": 3}}}),
        json!({"query": {"function_score": {"query": nearest, "weight": 3}}}),
        json!({"query": {"dis_max": {"queries": [nearest, {"term": {"color": {"value": "blue", "boost": 2}}}]}}}),
        json!({"query": {"knn": {"v": {"vector": of, "k": 2, "boost": 4}}}}),
        json!({"query": {"knn": {"v": {"vector": of, "k": 5}}}, "from": 1, "size": 2}),
        json!({"query": {"knn": {"v": {"vector": of, "k": 5}}}, "min_score": 0.4}),
        json!({"query": {"knn": {"v": {"vector": of, "k": 3}}}, "sort": [{"color": "asc"}, "_score"]}),
        json!({"query": {"exists": {"field": "v"}}, "size": 1}),
    ];
    let mut t = index("knn-filter", &vectors(json!({})), &seven()).await;
    let lines = found(&mut t, searches).await;
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn searches_that_are_refused() {
    let on = |field: &str, params: Value| {
        let mut query = json!({"query": {"knn": {}}});
        query["query"]["knn"][field] = params;
        query
    };
    let of = json!([1, 0]);
    let mut searches: Vec<Value> = [
        json!({}),
        json!({"k": 0}),
        json!({"k": 10001}),
        json!({"k": null}),
        json!({"k": 1, "min_score": 1}),
        json!({"min_score": 0}),
        json!({"min_score": 2}),
        json!({"max_distance": -1}),
        json!({"k": 1, "x": 1}),
        json!({"k": 1, "expand_nested_docs": true}),
        json!({"k": 1, "vector": [1]}),
        json!({"k": 1, "vector": []}),
        json!({"k": 1, "vector": {}}),
        json!({"k": 1, "vector": ["a", 1]}),
        json!({"k": 1, "vector": [1e39, 1]}),
        json!({"k": 1, "filter": []}),
        json!({"k": 1, "ignore_unmapped": "x"}),
        json!({"k": 1, "method_parameters": 5}),
        json!({"k": 1, "method_parameters": {}}),
        json!({"k": 1, "method_parameters": {"ef_search": 0}}),
        json!({"k": 1, "rescore": 5}),
        json!({"k": 1, "rescore": {"x": 1}}),
        json!({"k": 1, "rescore": {"oversample_factor": 0.5}}),
        json!({"k": 1, "rescore": {"oversample_factor": 101}}),
    ]
    .into_iter()
    .map(|params| {
        let mut all = json!({"vector": of});
        for (name, value) in params.as_object().unwrap() {
            all[name] = value.clone();
        }
        by(&all)
    })
    .collect();
    searches.extend([
        json!({"query": {"knn": {}}}),
        json!({"query": {"knn": []}}),
        by(&json!(5)),
        by(&json!([])),
        by(&of),
        json!({"query": {"knn": {"v": {"vector": of, "k": 1}, "o.v": {"vector": [1], "k": 1}}}}),
        on("color", json!({"vector": of, "k": 1})),
        on("zz", json!({"vector": of, "k": 1})),
        on("zz", json!({"vector": of, "k": 1, "ignore_unmapped": true})),
        on("o.v", json!({"vector": [1], "k": 1})),
        json!({"query": {"term": {"v": 1}}}),
        json!({"query": {"range": {"v": {"gte": 1}}}}),
        json!({"query": {"prefix": {"v": "1"}}}),
        json!({"query": {"match": {"v": 1}}}),
    ]);
    let mut t = index("knn-refused", &vectors(json!({})), &seven()).await;
    let lines = found(&mut t, searches).await;
    t.finish().await;
    assert_json_snapshot!(lines);
}

/// Each shard gives its `k` nearest, and a document without a vector is none of them.
#[tokio::test]
async fn every_shard_gives_its_nearest() {
    let body = json!({
        "settings": {"index.knn": true, "number_of_shards": 3, "number_of_replicas": 0},
        "mappings": {"properties": {"v": vectors(json!({}))}},
    });
    let mut t = Transcript::create("knn-shards", &body).await;
    let mut bulk = String::new();
    for id in 0..12 {
        writeln!(
            bulk,
            "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"v\":[{id},0]}}"
        )
        .unwrap();
    }
    bulk.push_str("{\"index\":{\"_id\":\"none\"}}\n{\"a\":1}\n");
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    let search = by(&json!({"vector": [0, 0], "k": 2}));

    let lines = found(&mut t, vec![search]).await;

    t.finish().await;
    assert_json_snapshot!(lines);
}

/// What is kept in short is compared in full at the end, so the scores are those of the vectors.
#[tokio::test]
async fn compressed_vectors_score_as_whole_ones() {
    let mut lines = Vec::new();
    for params in [
        json!({"mode": "on_disk"}),
        json!({"mode": "on_disk", "space_type": "cosinesimil"}),
        json!({"compression_level": "16x", "space_type": "innerproduct"}),
    ] {
        let mut t = index("knn-compressed", &vectors(params), &seven()).await;
        let searches = [
            json!({"k": 3}),
            json!({"k": 3, "rescore": {"oversample_factor": 2}}),
            json!({"min_score": 0.3}),
        ];
        let searches = searches.into_iter().map(|mut params| {
            params["vector"] = json!([1, 0.5]);
            by(&params)
        });
        lines.extend(found(&mut t, searches.collect()).await);
        t.finish().await;
    }
    assert_json_snapshot!(lines);
}
