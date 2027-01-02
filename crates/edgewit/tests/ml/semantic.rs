//! Fields of the type `semantic` (ADR 0510): their models embed the texts of documents and of searches. The model `d` makes of
//! a text its length and two numbers that are always the same, and `s` its words, each as long as it is.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS,
    setup::{App, app, reason},
    sparse::weighing,
};

/// A node with both models.
#[fixture]
async fn models(#[future(awt)] app: App) -> App {
    app.model_of("unused", ("c", app.connector())).await;
    let config = json!({
        "model_type": "TEXT_EMBEDDING", "embedding_dimension": 3, "framework_type": "SENTENCE_TRANSFORMERS",
        "additional_config": {"space_type": "l2"},
    });
    register(&app, "d", "c", config).await;
    weighing(&app, "words").await;
    register(&app, "s", "words", json!({"model_type": "SPARSE_ENCODING"})).await;
    app
}

async fn register(app: &App, name: &str, connector: &str, config: Value) {
    let model = json!({
        "name": name, "model_id": name, "function_name": "remote", "connector_id": connector, "model_config": config,
    });
    app.done(&format!("POST {MODELS}/_register"), model).await;
}

/// The index `name` with these `fields`.
async fn index(app: &App, name: &str, fields: Value) {
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": fields}});
    app.done(&format!("PUT /{name}"), body).await;
}

fn semantic(model: &str) -> Value {
    json!({"type": "semantic", "model_id": model})
}

/// Writes `documents` to `index`, with the ids 0, 1 and so on; the status of each.
async fn write(app: &App, index: &str, documents: &[Value]) -> Vec<(u64, String)> {
    let lines = documents.iter().enumerate();
    let lines = lines.map(|(id, document)| {
        let action = json!({"index": {"_id": id.to_string()}});
        format!("{action}\n{document}\n")
    });
    let lines: Vec<String> = lines.collect();
    let request = app
        .server
        .post(&format!("/{index}/_bulk?refresh=true"))
        .content_type("application/json");
    let answer: Value = request.bytes(lines.concat().into()).await.json();
    let items = answer["items"].as_array().cloned().unwrap_or_default();
    items
        .iter()
        .map(|item| {
            let item = &item["index"];
            let reason = item["error"]["reason"].as_str().unwrap_or_default();
            (
                item["status"].as_u64().unwrap_or_default(),
                reason.to_owned(),
            )
        })
        .collect()
}

/// The texts of each request that the model `d` got since the last call of this.
fn heard(app: &App) -> Vec<Value> {
    let heard = std::mem::take(&mut *app.heard.lock().expect("a lock"));
    heard
        .into_iter()
        .map(|(_, mut body)| body["input"].take())
        .collect()
}

/// The ids that `query` finds in `target`, the best first.
async fn found(app: &App, target: &str, query: &Value) -> Vec<String> {
    let answer = app
        .done(&format!("POST /{target}/_search"), json!({"query": query}))
        .await;
    assert_eq!(answer["_shards"]["failed"], 0, "{answer}");
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let id = |hit: &Value| hit["_id"].as_str().expect("an id").to_owned();
    hits.iter().map(id).collect()
}

fn asks(field: &str, text: &str) -> Value {
    json!({"neural": {field: {"query_text": text}}})
}

#[rstest]
#[case::vectors(semantic("d"), &["1", "0", "2"])]
#[case::words(semantic("s"), &["1"])]
#[case::parts_with_vectors(json!({"type": "semantic", "model_id": "d", "chunking": true}), &["1", "0", "2"])]
#[case::parts_with_words(json!({"type": "semantic", "model_id": "s", "chunking": true}), &["1"])]
#[tokio::test]
async fn a_search_finds_texts_by_what_the_model_says(
    #[future(awt)] models: App,
    #[case] field: Value,
    #[case] expected: &[&str],
) {
    index(&models, "t", json!({"f": field})).await;
    let texts = ["a fan", "motor noise", "nothing that is near to it"];
    let documents = texts.map(|text| json!({"f": text}));
    let statuses = write(&models, "t", &documents).await;
    assert!(statuses.iter().all(|(status, _)| *status == 201));
    assert_eq!(
        found(&models, "t", &asks("f", "noise motor")).await,
        expected
    );
}

/// The object for the embedding is mapped with the field, in an index, in new fields of it, and in templates.
#[rstest]
#[case::index("PUT /t", "/t/_mapping", "/t/mappings", json!({"settings": {"index.knn": true}, "mappings": null}))]
#[case::index_template("PUT /_index_template/t", "/_index_template/t", "/index_templates/0/index_template/template/mappings", json!({"index_patterns": ["u"], "template": {"settings": {"index.knn": true}, "mappings": null}}))]
#[case::component("PUT /_component_template/t", "/_component_template/t", "/component_templates/0/component_template/template/mappings", json!({"template": {"settings": {"index.knn": true}, "mappings": null}}))]
#[case::old_template("PUT /_template/t", "/_template/t", "/t/mappings", json!({"index_patterns": ["u"], "settings": {"index.knn": true}, "mappings": null}))]
#[case::new_field("PUT /old/_mapping", "/old/_mapping", "/old/mappings", Value::Null)]
#[tokio::test]
async fn the_embedding_is_mapped_with_the_field(
    #[future(awt)] models: App,
    #[case] request: &str,
    #[case] shown: &str,
    #[case] place: &str,
    #[case] mut body: Value,
) {
    index(&models, "old", json!({"k": {"type": "keyword"}})).await;
    let mappings = json!({"properties": {"f": semantic("d")}});
    if body.is_null() {
        body = mappings;
    } else if body.get("mappings").is_some() {
        body["mappings"] = mappings;
    } else {
        body["template"]["mappings"] = mappings;
    }
    models.done(request, body).await;
    let shown = models.seen(shown).await;
    let fields = &shown.pointer(place).unwrap_or(&shown)["properties"];
    assert_eq!(fields["f"]["type"], "semantic", "{shown}");
    let embedding = &fields["f_semantic_info"]["properties"]["embedding"];
    assert_eq!(embedding["type"], "knn_vector", "{shown}");
    assert_eq!(embedding["dimension"], 3, "{shown}");
}

#[rstest]
#[case::no_model(json!({"type": "semantic"}), 400, "model_id is required for the semantic field at f")]
#[case::unknown(
    semantic("zz"),
    500,
    "Failed to fetch model [zz]: Failed to find model with the provided model id: zz"
)]
#[case::without_dimension(
    semantic("unused"),
    400,
    "Failed to transform the mapping for the semantic field at f due to Model config is null for the remote model unused."
)]
#[tokio::test]
async fn a_field_needs_a_model_that_embeds(
    #[future(awt)] models: App,
    #[case] field: Value,
    #[case] status: u16,
    #[case] expected: &str,
) {
    let body = json!({"mappings": {"properties": {"f": field}}});
    let (got, answer) = models.call("PUT /t", Some(body)).await;
    assert_eq!((got, reason(&answer)), (status, expected));
    assert_eq!(models.call("GET /t", None).await.0, 404);
}

/// The cluster settings say which model is meant.
#[rstest]
#[tokio::test]
async fn a_field_finds_its_model_by_what_it_does(#[future(awt)] models: App) {
    let setting = "plugins.neural_search.model_selection.model_id.dense.english";
    let settings = json!({"persistent": {setting: "d"}});
    models.done("PUT /_cluster/settings", settings).await;
    let field = json!({"type": "semantic", "model_selection": {"model_type": "dense"}});
    index(&models, "t", json!({"f": field})).await;
    let shown = models.seen("/t/_mapping").await;
    let expected = json!({
        "type": "semantic", "raw_field_type": "text", "model_id": "d",
        "model_selection": {"language_option": "ENGLISH", "model_type": "DENSE"},
    });
    assert_eq!(shown["t"]["mappings"]["properties"]["f"], expected);
}

/// OpenSearch fails the whole request when one of its texts cannot be embedded.
#[rstest]
#[tokio::test]
async fn a_document_that_cannot_be_embedded_fails_alone(#[future(awt)] models: App) {
    index(&models, "t", json!({"f": semantic("d")})).await;
    let documents = [json!({"f": "a"}), json!({"f": 5}), json!({"k": "b"})];
    let expected =
        "Expect the semantic field at path: f to be a string but found: class java.lang.Integer.";
    assert_eq!(
        write(&models, "t", &documents).await,
        [
            (201, String::new()),
            (400, expected.to_owned()),
            (201, String::new())
        ]
    );
}

#[rstest]
#[case::ten_unless_told(json!({}), &[3])]
#[case::two(json!({"index.neural_search.semantic_ingest_batch_size": 2}), &[2, 1])]
#[tokio::test]
async fn documents_are_embedded_together(
    #[future(awt)] models: App,
    #[case] mut settings: Value,
    #[case] expected: &[usize],
) {
    settings["index.knn"] = true.into();
    let mappings = json!({"properties": {"f": semantic("d")}});
    models
        .done(
            "PUT /t",
            json!({"settings": settings, "mappings": mappings}),
        )
        .await;
    heard(&models);
    let documents = ["a", "bb", "ccc"].map(|text| json!({"f": text}));
    write(&models, "t", &documents).await;
    let mut sizes: Vec<usize> = heard(&models)
        .iter()
        .map(|texts| texts.as_array().map_or(0, Vec::len))
        .collect();
    sizes.sort_unstable_by(|one, other| other.cmp(one));
    assert_eq!(sizes, expected);
}

/// An update embeds the text again, and one that changes nothing does not.
#[rstest]
#[tokio::test]
async fn an_update_embeds_the_new_text(#[future(awt)] models: App) {
    let mut field = semantic("d");
    field["skip_existing_embedding"] = true.into();
    index(&models, "t", json!({"f": field})).await;
    write(&models, "t", &[json!({"f": "one"})]).await;
    heard(&models);
    for (change, expected) in [
        (json!({"f": "three"}), vec![json!(["three"])]),
        (json!({"f": "three"}), vec![]),
        (json!({"k": "x"}), vec![]),
    ] {
        let body = json!({"doc": change});
        models.done("POST /t/_update/0?refresh=true", body).await;
        assert_eq!(heard(&models), expected, "{change}");
    }
    let stored = models.seen("/t/_source/0").await;
    let info = &stored["f_semantic_info"];
    assert_eq!(info["embedding"], json!([5.0, 0.5, -1.25]), "{stored}");
    assert_eq!(
        info["model"],
        json!({"id": "d", "name": "d", "type": "REMOTE_TEXT_EMBEDDING"})
    );
}

/// What the pipelines make of a document is what is embedded, and a dropped one is not.
#[rstest]
#[tokio::test]
async fn texts_are_embedded_after_the_pipelines(#[future(awt)] models: App) {
    index(&models, "t", json!({"f": semantic("d")})).await;
    let set = json!([
        {"drop": {"if": "ctx.k == 'no'"}},
        {"set": {"field": "f", "value": "made of {{k}}"}},
    ]);
    models
        .done("PUT /_ingest/pipeline/p", json!({"processors": set}))
        .await;
    heard(&models);
    for kind in ["it", "no"] {
        let request = "PUT /t/_doc/1?pipeline=p";
        models.call(request, Some(json!({"k": kind}))).await;
    }
    assert_eq!(heard(&models), [json!(["made of it"])]);
}

#[rstest]
#[tokio::test]
async fn nothing_is_embedded_when_the_cluster_says_so(#[future(awt)] models: App) {
    index(&models, "t", json!({"f": semantic("d")})).await;
    let setting = "cluster.ingest.system_pipeline_enabled";
    let settings = json!({"persistent": {setting: false}});
    models.done("PUT /_cluster/settings", settings).await;
    heard(&models);
    write(&models, "t", &[json!({"f": "one"})]).await;
    assert_eq!(models.seen("/t/_source/0").await, json!({"f": "one"}));
    assert_eq!(heard(&models), Vec::<Value>::new());
}

/// Each index has its own way, and one without the field finds nothing.
#[rstest]
#[tokio::test]
async fn one_search_asks_indices_that_differ(#[future(awt)] models: App) {
    let parts = json!({"type": "semantic", "model_id": "d", "chunking": true});
    index(&models, "whole", json!({"f": semantic("d")})).await;
    index(&models, "parts", json!({"f": parts})).await;
    index(&models, "none", json!({"k": {"type": "keyword"}})).await;
    write(&models, "whole", &[json!({"f": "1"})]).await;
    write(&models, "parts", &[json!({"k": "x"}), json!({"f": "22"})]).await;
    write(
        &models,
        "none",
        &[json!({"k": "x"}), json!({"k": "x"}), json!({"k": "x"})],
    )
    .await;
    heard(&models);
    let found = found(&models, "whole,parts,none", &asks("f", "333")).await;
    assert_eq!(found, ["1", "0"]);
    assert_eq!(heard(&models), [json!(["333"])]);
}

/// Every request with a query knows the field.
#[rstest]
#[case::count("/t/_count", json!({"query": null}), "/count", json!(2))]
#[case::explain("/t/_explain/0", json!({"query": null}), "/matched", json!(true))]
#[case::validate("/t/_validate/query", json!({"query": null}), "/valid", json!(true))]
#[case::by_query("/t/_update_by_query", json!({"query": null}), "/total", json!(2))]
#[case::template("/t/_search/template", json!({"source": {"query": null}}), "/hits/total/value", json!(2))]
#[tokio::test]
async fn other_requests_ask_too(
    #[future(awt)] models: App,
    #[case] path: &str,
    #[case] mut body: Value,
    #[case] place: &str,
    #[case] expected: Value,
) {
    index(&models, "t", json!({"f": semantic("d")})).await;
    write(&models, "t", &[json!({"f": "1"}), json!({"f": "22"})]).await;
    let holder = match body.get("source") {
        Some(_) => &mut body["source"],
        None => &mut body,
    };
    holder["query"] = asks("f", "333");
    let answer = models.done(&format!("POST {path}"), body).await;
    assert_eq!(answer.pointer(place), Some(&expected), "{answer}");
}

#[rstest]
#[case::text(
    "k",
    "Failed to process the neural query against the field k because its type is not supported. It should be one of [semantic,knn_vector]"
)]
#[case::unmapped("zz", "Invalid neural query: model_id must be provided.")]
#[tokio::test]
async fn a_search_without_a_model_needs_such_a_field(
    #[future(awt)] models: App,
    #[case] field: &str,
    #[case] expected: &str,
) {
    let fields = json!({"f": semantic("d"), "k": {"type": "keyword"}});
    index(&models, "t", fields).await;
    let body = json!({"query": asks(field, "x")});
    let (status, answer) = models.call("POST /t/_search", Some(body)).await;
    assert_eq!((status, reason(&answer)), (400, expected));
}
