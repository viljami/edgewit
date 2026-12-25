//! `index.similarity`: how an index weighs words, as OpenSearch 3.10.1 answers it (ADR 0272).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/text/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    shapes::refusal,
};

const TEXTS: [&str; 6] = [
    "lamp lamp lamp lamp lamp",
    "desk lamp",
    "oak desk lamp with a dimmer",
    "oak desk",
    "floor cushion",
    "a lamp for the desk and a desk for the lamp",
];

/// An index of one shard with `similarities`, a `text` field of the same name for each, and [`TEXTS`] in all of them.
async fn index_of(similarities: &Value) -> String {
    let index = unique_name("similarity");
    let names = similarities.as_object().unwrap().keys();
    let fields: Map<String, Value> = names
        .map(|name| (name.clone(), json!({"type": "text", "similarity": name})))
        .collect();
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "similarity": similarities},
        "mappings": {"properties": &fields},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    for (id, text) in TEXTS.iter().enumerate() {
        let source: Map<String, Value> = fields
            .keys()
            .map(|field| (field.clone(), json!(text)))
            .collect();
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, _) = call("PUT", &path, Some(&json!(source).to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    index
}

/// `value` with four digits of each fraction, as the last ones depend on the order of additions, and without the numbers of
/// documents inside a segment.
fn rounded(value: &Value) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => {
            json!(format!("{:.4}", number.as_f64().unwrap()))
        }
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.clone(), rounded(value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(list) => list.iter().map(rounded).collect(),
        Value::String(text) => match text.split_once(" in ") {
            Some((start, _)) if start.starts_with("weight(") => json!(start),
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

/// The score of each document that `query` finds.
async fn found(index: &str, query: &Value) -> Value {
    let body = json!({ "query": query }).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let scores: Map<String, Value> = hits
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap().to_owned();
            (id, rounded(&hit["_score"]))
        })
        .collect();
    scores.into()
}

fn formulas() -> Value {
    json!({
        "default": {"type": "BM25", "k1": 0.3, "b": 0.3},
        "once": {"type": "BM25", "k1": 0},
        "any_length": {"type": "BM25", "b": 0},
        "every_word": {"type": "BM25", "discount_overlaps": false},
        "legacy": {"type": "LegacyBM25"},
        "flat": {"type": "boolean"},
        "dfr_g": {"type": "DFR", "basic_model": "g", "after_effect": "l", "normalization": "h2"},
        "dfr_if": {"type": "DFR", "basic_model": "if", "after_effect": "b", "normalization": "h1", "normalization.h1.c": 2},
        "dfr_in": {"type": "DFR", "basic_model": "in", "after_effect": "l", "normalization": "h3"},
        "dfr_ine": {"type": "DFR", "basic_model": "ine", "after_effect": "b", "normalization": "z"},
        "ib_ll": {"type": "IB", "distribution": "ll", "lambda": "df", "normalization": "no"},
        "ib_spl": {"type": "IB", "distribution": "spl", "lambda": "ttf", "normalization": "h2"},
        "dfi_standardized": {"type": "DFI", "independence_measure": "standardized"},
        "dfi_saturated": {"type": "DFI", "independence_measure": "saturated"},
        "dfi_chisquared": {"type": "DFI", "independence_measure": "chisquared"},
        "dirichlet": {"type": "LMDirichlet", "mu": 5},
        "jelinek_mercer": {"type": "LMJelinekMercer"},
    })
}

#[tokio::test]
async fn formulas_that_weigh_words() {
    let formulas = formulas();
    let index = index_of(&formulas).await;
    let mut seen = Map::new();
    for name in formulas.as_object().unwrap().keys() {
        for (kind, query) in [
            ("word", json!({"match": {name: "lamp"}})),
            ("words", json!({"match": {name: "desk lamp"}})),
            (
                "phrase",
                json!({"match_phrase": {name: {"query": "desk lamp", "slop": 3, "boost": 2}}}),
            ),
        ] {
            seen.insert(format!("{name} {kind}"), found(&index, &query).await);
        }
    }
    let combined = json!({"combined_fields": {"query": "desk lamp", "fields": ["once", "flat"]}});
    seen.insert("combined".to_owned(), found(&index, &combined).await);
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}

#[tokio::test]
async fn formulas_that_explain_themselves() {
    let formulas = formulas();
    let index = index_of(&formulas).await;
    let mut seen = Map::new();
    for name in formulas.as_object().unwrap().keys() {
        let body = json!({"query": {"match": {name: "lamp"}}}).to_string();
        let answer = ok("POST", &format!("/{index}/_explain/1"), Some(&body)).await;
        seen.insert(name.clone(), rounded(&answer["explanation"]));
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}

/// What `PUT /{index}` answers to the similarity `name` with `settings`.
async fn refused(name: &str, settings: &Value) -> String {
    let index = unique_name("similarity");
    let body = json!({"settings": {"similarity": {name: settings}}}).to_string();
    let (status, answer) = call("PUT", &format!("/{index}"), Some(&body)).await;
    delete_index_quietly(&index).await;
    if status == StatusCode::OK {
        return "accepted".to_owned();
    }
    format!("{status} {}", refusal(&answer))
}

#[rstest]
#[case::bm25("BM25", json!([
    {}, {"k1": 0, "b": 0}, {"k1": "1.5"}, {"k1": -1}, {"k1": "NaN"}, {"k1": 1e39}, {"b": -0.1}, {"b": 1.1}, {"k1": "x"},
    {"discount_overlaps": "x"}, {"z": 1, "kk": 2}, {"k1": null},
]))]
#[case::legacy_bm25("LegacyBM25", json!([{"k1": 2, "b": 1}, {"b": 2}, {"x": 1}]))]
#[case::flat("boolean", json!([{}, {"k1": 1}]))]
#[case::classic("classic", json!([{}]))]
#[case::dfr("DFR", json!([
    {}, {"basic_model": "p"}, {"basic_model": "x"}, {"basic_model": "g"}, {"basic_model": "g", "after_effect": "no"},
    {"basic_model": "g", "after_effect": "b"}, {"basic_model": "g", "after_effect": "b", "normalization": "h4"},
    {"basic_model": "g", "after_effect": "b", "normalization": "h1", "normalization.h1.c": -1},
    {"basic_model": "g", "after_effect": "b", "normalization": "h2", "normalization.h1.c": 1},
    {"basic_model": "g", "after_effect": "b", "normalization": "z", "normalization.z.z": 0.5},
]))]
#[case::ib("IB", json!([{}, {"distribution": "x"}, {"distribution": "ll"}, {"distribution": "ll", "lambda": "df"}]))]
#[case::dfi("DFI", json!([{}, {"independence_measure": "x"}]))]
#[case::dirichlet("LMDirichlet", json!([{"mu": 0}, {"mu": -1}, {"lambda": 1}]))]
#[case::jelinek_mercer("LMJelinekMercer", json!([{"lambda": 1}, {"lambda": 0}, {"lambda": 1.1}]))]
#[tokio::test]
async fn settings_of(#[case] kind: &str, #[case] settings: Value) {
    let mut seen = Map::new();
    for given in settings.as_array().unwrap() {
        let mut settings = given.clone();
        settings["type"] = kind.into();
        seen.insert(given.to_string(), refused("s", &settings).await.into());
    }
    insta::with_settings!({snapshot_suffix => kind}, {
        assert_json_snapshot!("settings_of", seen);
    });
}

#[tokio::test]
async fn names() {
    let mut seen = Map::new();
    let of_a_type = json!({"type": "BM25", "k1": 1});
    for name in ["default", "base", "S 1"] {
        seen.insert(name.to_owned(), refused(name, &of_a_type).await.into());
    }
    let untyped = refused("s", &json!({"k1": 1})).await;
    seen.insert("untyped".to_owned(), untyped.into());
    let unknown = refused("s", &json!({"type": "bm25"})).await;
    seen.insert("unknown".to_owned(), unknown.into());
    let text = refused("s", &json!("BM25")).await;
    seen.insert("text".to_owned(), text.into());
    assert_json_snapshot!(seen);
}

/// `default` is for the fields that name none. It changes while the index is closed, for the documents that it has too.
#[tokio::test]
async fn another_default() {
    let index = index_of(&json!({})).await;
    let mapping =
        json!({"properties": {"t": {"type": "text"}, "b": {"type": "text", "similarity": "BM25"}}})
            .to_string();
    ok("PUT", &format!("/{index}/_mapping"), Some(&mapping)).await;
    for (id, text) in TEXTS.iter().enumerate() {
        let source = json!({"t": text, "b": text}).to_string();
        ok(
            "PUT",
            &format!("/{index}/_doc/{id}?refresh=true"),
            Some(&source),
        )
        .await;
    }
    let settings = format!("/{index}/_settings");
    let once = json!({"index.similarity.default": {"type": "BM25", "k1": 0}}).to_string();
    let query = |field: &str| json!({"match": {field: "lamp"}});
    let before = found(&index, &query("t")).await;
    assert_eq!(before, found(&index, &query("b")).await);

    let flat = json!({"index.similarity.default.type": "boolean"}).to_string();
    let (status, answer) = call("PUT", &settings, Some(&flat)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let reason = answer["error"]["reason"].as_str().unwrap();
    let start =
        "Can't update non dynamic settings [[index.similarity.default.type]] for open indices [[";
    assert!(reason.starts_with(start), "{reason}");

    ok("POST", &format!("/{index}/_close"), None).await;
    ok("PUT", &settings, Some(&once)).await;
    ok(
        "POST",
        &format!("/{index}/_open?wait_for_active_shards=1"),
        None,
    )
    .await;
    let shown = ok("GET", &settings, None).await;
    let after = json!({
        "shown": shown[&index]["settings"]["index"]["similarity"],
        "before": before,
        "t": found(&index, &query("t")).await,
        "b": found(&index, &query("b")).await,
    });
    delete_index_quietly(&index).await;
    assert_json_snapshot!(after);
}

/// A field names a similarity of its index, and keeps it.
#[tokio::test]
async fn fields_name_them() {
    let index =
        index_of(&json!({"s": {"type": "LMJelinekMercer"}, "r": {"type": "boolean"}})).await;
    let mut seen = Map::new();
    for (field, name) in [("new", "s"), ("new2", "x"), ("s", "r"), ("s", "s")] {
        let body = json!({"properties": {field: {"type": "text", "similarity": name}}}).to_string();
        let (status, answer) = call("PUT", &format!("/{index}/_mapping"), Some(&body)).await;
        let answer = if status == StatusCode::OK {
            "accepted".to_owned()
        } else {
            refusal(&answer)
        };
        seen.insert(format!("{field}: {name}"), answer.into());
    }
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}

#[tokio::test]
async fn templates_are_checked() {
    let name = unique_name("similarity");
    let path = format!("/_index_template/{name}");
    let template = |kind: &str| {
        json!({
            "index_patterns": [format!("{name}-*")],
            "template": {"settings": {"similarity": {"default": {"type": kind}}}},
        })
        .to_string()
    };
    let (status, answer) = call("PUT", &path, Some(&template("x"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let cause = &answer["error"]["caused_by"]["reason"];
    assert_eq!(cause, "Unknown Similarity type [x] for [default]");
    ok("PUT", &path, Some(&template("boolean"))).await;
    let index = format!("{name}-1");
    let source = r#"{"t": "a a a"}"#;
    let (status, _) = call(
        "PUT",
        &format!("/{index}/_doc/1?refresh=true"),
        Some(source),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let scores = found(&index, &json!({"match": {"t": "a"}})).await;
    delete_index_quietly(&index).await;
    ok("DELETE", &path, None).await;
    assert_eq!(scores, json!({"1": "1.0000"}));
}
