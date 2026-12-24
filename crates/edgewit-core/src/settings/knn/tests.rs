//! The settings of vectors: which are taken, which change later, and how they are shown.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta, create_body::CreateBody, mapping::SearchedBy, render, settings::Update,
};

fn created(settings: &Value) -> Result<CreateBody, String> {
    let body = json!({"settings": settings}).to_string();
    CreateBody::parse(body.as_bytes()).map_err(|err| err.reason)
}

#[rstest]
#[case::on(json!({"index.knn": true}), SearchedBy::Nearness)]
#[case::as_text(json!({"index": {"knn": "true"}}), SearchedBy::Nearness)]
#[case::off(json!({"index.knn": false}), SearchedBy::Scripts)]
#[case::not_given(json!({"index.knn.algo_param.ef_search": 2}), SearchedBy::Scripts)]
fn vectors_are_searched_when_the_index_says_so(#[case] settings: Value, #[case] by: SearchedBy) {
    let body = created(&settings).unwrap();

    assert_eq!(body.settings.knn(), by);
    assert_eq!(body.mappings.knn, by);
}

#[rstest]
#[case::flag(
    "index.knn",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::ef_search(
    "index.knn.algo_param.ef_search",
    "1",
    "Failed to parse value [1] for setting [index.knn.algo_param.ef_search] must be >= 2"
)]
#[case::threshold(
    "index.knn.advanced.approximate_threshold",
    "-2",
    "Failed to parse value [-2] for setting [index.knn.advanced.approximate_threshold] must be >= -1"
)]
#[case::filtered(
    "index.knn.advanced.filtered_exact_search_threshold",
    "-2",
    "Failed to parse value [-2] for setting [index.knn.advanced.filtered_exact_search_threshold] must be >= -1"
)]
fn a_value_out_of_range_is_refused(#[case] key: &str, #[case] value: &str, #[case] why: &str) {
    let refused = created(&json!({key: value})).unwrap_err();

    assert_eq!(refused, why);
}

#[rstest]
#[case::knn("index.knn", "true", false)]
#[case::memory_optimized("index.knn.memory_optimized_search", "true", false)]
#[case::derived_source("index.knn.derived_source.enabled", "true", false)]
#[case::ef_search("index.knn.algo_param.ef_search", "2", true)]
#[case::threshold("index.knn.advanced.approximate_threshold", "-1", true)]
#[case::filtered("index.knn.advanced.filtered_exact_search_threshold", "-1", true)]
#[case::rescoring("index.knn.disk.vector.shard_level_rescoring_disabled", "true", true)]
#[case::exact("index.knn.faiss.efficient_filter.disable_exact_search", "true", true)]
fn some_settings_change_on_an_open_index(
    #[case] key: &str,
    #[case] value: &str,
    #[case] changes: bool,
) {
    let body = json!({key: value});
    let update = Update::from_body(body.to_string().as_bytes()).unwrap();
    let mut meta = IndexMeta::new("a").unwrap();

    let answer = meta
        .settings
        .update(&update, "a", "u", &meta.mappings, false);

    assert!(created(&body).is_ok());
    assert_eq!(answer.is_ok(), changes);
}

#[test]
fn those_beside_a_setting_with_a_value_keep_their_dot() {
    let shown = |settings: Value| {
        let mut meta = IndexMeta::new("a").unwrap();
        meta.settings = created(&settings).unwrap().settings;
        let shown = render::index(&meta)["settings"]["index"].take();
        let own = |(name, _): &(&String, &Value)| name.starts_with("knn");
        let shown = shown.as_object().unwrap().iter().filter(own);
        shown
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<Value>()
    };
    let tuned =
        json!({"index.knn.algo_param.ef_search": 5, "index.knn.advanced.approximate_threshold": 1});
    let mut on = tuned.clone();
    on["index.knn"] = true.into();

    assert_eq!(
        shown(on),
        json!({
            "knn": "true",
            "knn.algo_param": {"ef_search": "5"},
            "knn.advanced": {"approximate_threshold": "1"},
        })
    );
    assert_eq!(
        shown(tuned),
        json!({"knn": {"algo_param": {"ef_search": "5"}, "advanced": {"approximate_threshold": "1"}}})
    );
}
