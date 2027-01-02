//! Vectors that models make of the texts of documents and of searches (ADR 0341). The model server embeds a text as its
//! length, so the nearest text is the one that is as long.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS,
    setup::{App, app, reason},
};

/// The index `texts`, whose pipeline `embed` puts the vector of `t` into `v`.
#[fixture]
async fn texts(#[future(awt)] app: App) -> App {
    app.model().await;
    let embed =
        json!({"text_embedding": {"model_id": "m", "field_map": {"t": "v"}, "batch_size": 10}});
    app.done(
        "PUT /_ingest/pipeline/embed",
        json!({"processors": [embed]}),
    )
    .await;
    let mappings =
        json!({"properties": {"v": {"type": "knn_vector", "dimension": 3, "space_type": "l2"}}});
    let settings = json!({"index.knn": true, "default_pipeline": "embed"});
    app.done(
        "PUT /texts",
        json!({"settings": settings, "mappings": mappings}),
    )
    .await;
    app
}

/// The texts of each request that the model server was sent since the last call of this.
fn asked(app: &App) -> Vec<Value> {
    let mut heard = app.heard.lock().expect("a lock");
    heard
        .drain(..)
        .map(|(_, body)| body["input"].clone())
        .collect()
}

/// Writes `lines` with a `_bulk` of `texts`.
async fn bulk(app: &App, lines: &[Value]) -> Value {
    let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
    let request = app.server.post("/texts/_bulk?refresh=true");
    let answer = request
        .content_type("application/x-ndjson")
        .text(lines.concat())
        .await;
    answer.json()
}

/// The ids that the search `body` finds.
async fn found(app: &App, body: Value) -> Vec<String> {
    let answer = app.done("POST /texts/_search", body).await;
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    hits.iter()
        .map(|hit| hit["_id"].as_str().expect("an id").to_owned())
        .collect()
}

fn nearest(text: &str, k: usize) -> Value {
    json!({"neural": {"v": {"query_text": text, "model_id": "m", "k": k}}})
}

async fn four(app: &App) {
    let index = |id: &str| json!({"index": {"_id": id}});
    let lines = [
        index("1"),
        json!({"t": "x"}),
        index("2"),
        json!({"t": "four"}),
        index("3"),
        json!({"t": "eight888"}),
        index("4"),
        json!({"n": 1}),
    ];
    let answer = bulk(app, &lines).await;
    assert_eq!(answer["errors"], false, "{answer}");
}

#[rstest]
#[tokio::test]
async fn documents_are_found_by_what_they_mean(#[future(awt)] texts: App) {
    four(&texts).await;
    assert_eq!(
        asked(&texts),
        [json!(["x", "four", "eight888"])],
        "in one request"
    );
    let stored = texts.seen("/texts/_doc/2").await;
    assert_eq!(
        stored["_source"],
        json!({"t": "four", "v": [4.0, 0.5, -1.25]})
    );
    assert_eq!(
        found(&texts, json!({"query": nearest("fiver", 1)})).await,
        ["2"]
    );
    assert_eq!(asked(&texts), [json!(["fiver"])]);
    let filtered = json!({"query": {"bool": {"must": nearest("fiver", 3), "must_not": {"term": {"_id": "2"}}}}});
    assert_eq!(found(&texts, filtered).await, ["3", "1"]);
}

#[rstest]
#[tokio::test]
async fn every_way_to_write_a_document_embeds_it(#[future(awt)] texts: App) {
    let (status, _) = texts
        .call("PUT /texts/_doc/1?refresh=true", Some(json!({"t": "x"})))
        .await;
    assert_eq!(status, 201);
    assert_eq!(asked(&texts), [json!(["x"])]);
    let copy =
        json!({"source": {"index": "texts"}, "dest": {"index": "copy", "pipeline": "embed"}});
    texts.done("POST /_reindex?refresh=true", copy).await;
    assert_eq!(asked(&texts), [json!(["x"])]);
    let docs = json!({"docs": [{"_source": {"t": "yy"}}, {"_source": {"t": "yy"}}]});
    let answer = texts
        .done("POST /_ingest/pipeline/embed/_simulate?verbose=true", docs)
        .await;
    for doc in answer["docs"].as_array().expect("documents") {
        let steps = doc["processor_results"].as_array().expect("steps");
        assert_eq!(steps.len(), 1, "{answer}");
        assert_eq!(steps[0]["doc"]["_source"]["v"], json!([2.0, 0.5, -1.25]));
    }
    assert_eq!(asked(&texts), [json!(["yy"])], "once for both");
}

/// The words find one document and the model another.
#[rstest]
#[tokio::test]
async fn words_and_meaning_are_joined_in_a_hybrid(#[future(awt)] texts: App) {
    four(&texts).await;
    let queries = [
        json!({"match": {"t": {"query": "x", "boost": 2}}}),
        nearest("fiver", 1),
    ];
    let search = json!({"query": {"hybrid": {"queries": queries}}});
    let mut found = found(&texts, search).await;
    found.sort_unstable();
    assert_eq!(found, ["1", "2"]);
}

/// The second processor asks for what the first one made.
#[rstest]
#[tokio::test]
async fn a_long_text_is_cut_and_each_part_embedded(#[future(awt)] texts: App) {
    let pipeline = json!({"processors": [
        {"text_chunking": {"field_map": {"t": "parts"}, "algorithm": {"delimiter": {"delimiter": "."}}}},
        {"text_embedding": {"model_id": "m", "field_map": {"parts": "vectors"}}},
        {"text_embedding": {"model_id": "m", "field_map": {"t": "v"}}},
    ]});
    texts.done("PUT /_ingest/pipeline/embed", pipeline).await;
    let answer = bulk(
        &texts,
        &[json!({"index": {"_id": "1"}}), json!({"t": "ab.c"})],
    )
    .await;
    assert_eq!(answer["errors"], false, "{answer}");
    let stored = texts.seen("/texts/_doc/1").await;
    let expected = json!({
        "t": "ab.c", "parts": ["ab.", "c"], "v": [4.0, 0.5, -1.25],
        "vectors": [{"knn": [3.0, 0.5, -1.25]}, {"knn": [1.0, 0.5, -1.25]}],
    });
    assert_eq!(stored["_source"], expected);
    // Both requests may go out together, and arrive in any order.
    let mut asked = asked(&texts);
    asked.sort_unstable_by_key(Value::to_string);
    assert_eq!(asked, [json!(["ab.", "c"]), json!(["ab.c"])]);
}

#[rstest]
#[tokio::test]
async fn an_index_says_how_many_words_a_text_may_have(#[future(awt)] texts: App) {
    let chunk =
        json!({"processors": [{"text_chunking": {"field_map": {"t": "parts"}, "algorithm": {}}}]});
    texts.done("PUT /_ingest/pipeline/embed", chunk).await;
    let settings = json!({"index.analyze.max_token_count": 2});
    texts.done("PUT /texts/_settings", settings).await;
    let (status, _) = texts
        .call("PUT /texts/_doc/1", Some(json!({"t": "a b"})))
        .await;
    assert_eq!(status, 201);
    let (_, answer) = texts
        .call("PUT /texts/_doc/1", Some(json!({"t": "a b c"})))
        .await;
    assert!(
        reason(&answer).contains("allowed maximum of [2]"),
        "{answer}"
    );
}

#[rstest]
#[tokio::test]
async fn an_unchanged_text_keeps_its_vector(#[future(awt)] texts: App) {
    let embed = json!({"model_id": "m", "field_map": {"t": "v"}, "skip_existing": true});
    let pipeline = json!({"processors": [{"text_embedding": embed}]});
    texts.done("PUT /_ingest/pipeline/embed", pipeline).await;
    for (document, expected) in [
        (json!({"t": "x"}), vec![json!(["x"])]),
        (json!({"t": "x", "n": 1}), vec![]),
        (json!({"t": "yy"}), vec![json!(["yy"])]),
    ] {
        texts.call("PUT /texts/_doc/1", Some(document)).await;
        assert_eq!(asked(&texts), expected);
    }
    let stored = texts.seen("/texts/_doc/1").await;
    assert_eq!(
        stored["_source"],
        json!({"t": "yy", "v": [2.0, 0.5, -1.25]})
    );
}

/// More texts than wait for one request.
#[rstest]
#[tokio::test]
async fn a_large_bulk_is_embedded_in_batches(#[future(awt)] texts: App) {
    let lines = (1..=300).flat_map(|n| {
        [
            json!({"index": {"_id": n.to_string()}}),
            json!({"t": "x".repeat(n)}),
        ]
    });
    let answer = bulk(&texts, &lines.collect::<Vec<_>>()).await;
    assert_eq!(answer["errors"], false, "{answer}");
    let ids = answer["items"].as_array().expect("items").iter();
    let ids: Vec<&str> = ids
        .filter_map(|item| item["index"]["_id"].as_str())
        .collect();
    let expected: Vec<String> = (1..=300).map(|n| n.to_string()).collect();
    assert_eq!(ids, expected, "in their order");
    let sizes = asked(&texts);
    let mut sizes: Vec<usize> = sizes
        .iter()
        .map(|texts| texts.as_array().expect("texts").len())
        .collect();
    // 256 texts wait, and then the rest. The requests of each go out together, and arrive in any order.
    let (first, rest) = sizes.split_at_mut(26);
    first.sort_unstable_by(|one, other| other.cmp(one));
    rest.sort_unstable_by(|one, other| other.cmp(one));
    let expected = [&[10; 25][..], &[6], &[10; 4], &[4]].concat();
    assert_eq!(sizes, expected);
    let stored = texts.seen("/texts/_doc/300").await;
    assert_eq!(stored["_source"]["v"], json!([300.0, 0.5, -1.25]));
}

#[rstest]
#[tokio::test]
async fn a_document_whose_model_fails_is_refused_and_the_others_written(#[future(awt)] texts: App) {
    texts.call(&format!("DELETE {MODELS}/m"), None).await;
    let lines = [
        json!({"index": {"_id": "1"}}),
        json!({"t": "x"}),
        json!({"index": {"_id": "2"}}),
        json!({"n": 1}),
    ];
    let answer = bulk(&texts, &lines).await;
    let [refused, written] = [&answer["items"][0]["index"], &answer["items"][1]["index"]];
    let expected = json!({"type": "status_exception", "reason": "Failed to find model with the provided model id: m"});
    assert_eq!(
        (&refused["error"], &refused["status"]),
        (&expected, &json!(404))
    );
    assert_eq!(written["status"], 201);
    let (status, answer) = texts
        .call(
            "POST /texts/_search",
            Some(json!({"query": nearest("x", 1)})),
        )
        .await;
    assert_eq!(
        (status, reason(&answer)),
        (404, "Failed to find model with the provided model id: m")
    );
}

#[rstest]
#[tokio::test]
async fn a_failure_of_the_model_can_be_handled(#[future(awt)] texts: App) {
    texts.call(&format!("DELETE {MODELS}/m"), None).await;
    let handle = json!({"set": {"field": "why", "value": "{{_ingest.on_failure_message}}"}});
    let embed = json!({"model_id": "m", "field_map": {"t": "v"}, "on_failure": [handle]});
    let pipeline = json!({"processors": [{"text_embedding": embed}]});
    texts.done("PUT /_ingest/pipeline/embed", pipeline).await;
    let (status, _) = texts
        .call("PUT /texts/_doc/1", Some(json!({"t": "x"})))
        .await;
    assert_eq!(status, 201);
    let stored = texts.seen("/texts/_doc/1").await;
    assert_eq!(
        stored["_source"]["why"],
        "Failed to find model with the provided model id: m"
    );
}

#[rstest]
#[case::count("POST /texts/_count", "/count", json!(2))]
#[case::validate("GET /texts/_validate/query", "/valid", json!(true))]
#[case::explain("GET /texts/_explain/2", "/matched", json!(true))]
#[case::update("POST /texts/_update_by_query", "/updated", json!(2))]
#[case::delete("POST /texts/_delete_by_query", "/deleted", json!(2))]
#[tokio::test]
async fn whatever_takes_a_query_takes_a_neural_one(
    #[future(awt)] texts: App,
    #[case] request: &str,
    #[case] at: &str,
    #[case] expected: Value,
) {
    four(&texts).await;
    let answer = texts
        .done(request, json!({"query": nearest("four", 2)}))
        .await;
    assert_eq!(answer.pointer(at), Some(&expected), "{answer}");
}

#[rstest]
#[tokio::test]
async fn a_search_pipeline_names_the_model_for_the_queries(#[future(awt)] texts: App) {
    four(&texts).await;
    let enricher =
        json!({"request_processors": [{"neural_query_enricher": {"default_model_id": "m"}}]});
    texts.done("PUT /_search/pipeline/models", enricher).await;
    let search = json!({"query": {"neural": {"v": {"query_text": "four", "k": 1}}}});
    let (status, answer) = texts
        .call("POST /texts/_search", Some(search.clone()))
        .await;
    assert_eq!(
        (status, reason(&answer)),
        (400, "Invalid neural query: model_id must be provided.")
    );
    let default = json!({"index.search.default_pipeline": "models"});
    texts.done("PUT /texts/_settings", default).await;
    assert_eq!(found(&texts, search).await, ["2"]);
}

/// A text and its image are one input of the model.
#[rstest]
#[tokio::test]
async fn a_text_and_its_image_get_one_vector(#[future(awt)] app: App) {
    let mut connector = app.connector();
    let action = &mut connector["actions"][0];
    action["request_body"] = json!(
        "{\"input\": [\"${parameters.inputText:-}\"], \"image\": \"${parameters.inputImage:-}\"}"
    );
    action["pre_process_function"] = json!("connector.pre_process.bedrock.multimodal_embedding");
    app.model_of("m", ("c", connector)).await;
    let embed = json!({"text_image_embedding": {"model_id": "m", "embedding": "v",
        "field_map": {"text": "t", "image": "i"}}});
    app.done(
        "PUT /_ingest/pipeline/embed",
        json!({"processors": [embed]}),
    )
    .await;
    let write = json!({"t": "table", "i": "aGk="});
    let answer = app
        .call("PUT /things/_doc/1?pipeline=embed", Some(write))
        .await;
    assert_eq!(answer.0, 201, "{}", answer.1);
    let stored = app.seen("/things/_doc/1").await;
    assert_eq!(stored["_source"]["v"], json!([5, 0.5, -1.25]));
    let heard = app.heard.lock().expect("a lock");
    let (_, body) = heard.last().expect("a call");
    assert_eq!(*body, json!({"input": ["table"], "image": "aGk="}));
}
