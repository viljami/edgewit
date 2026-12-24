//! `index.query.default_field`, and the settings beside it that Edgewit keeps without need (ADR 0232).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::transcript::Transcript;

const SETTINGS: &str = "/{index}/_settings";

async fn articles(name: &str) -> Transcript {
    let mut t = Transcript::create(
        name,
        &json!({"mappings": {"properties": {
            "title": {"type": "text"},
            "body": {"type": "text"},
            "tag": {"type": "keyword"},
            "year": {"type": "long"},
            "headline": {"type": "alias", "path": "title"},
            "by": {"properties": {"name": {"type": "text"}}},
        }}}),
    )
    .await;
    let documents = [
        json!({"title": "one two", "body": "short nine", "tag": "kk", "year": 7}),
        json!({"title": "two four five nine", "body": "one two three", "tag": "one"}),
        json!({"title": ["aa two", "bb two"], "body": "ten", "by": {"name": "nine two"}}),
        json!({"title": "zebra", "body": "it is two"}),
    ];
    for (n, document) in (1..).zip(documents) {
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

/// A query that names no field searches those of the setting, and one that names a field still searches that one.
#[rstest]
#[case::one("searches-one", json!("title"))]
#[case::with_boosts("searches-boosts", json!(["body^3", "title"]))]
#[case::a_text_with_two("searches-two", json!("title, body"))]
#[case::patterns("searches-patterns", json!(["by.*", "ta*"]))]
#[case::an_alias("searches-alias", json!(["headline"]))]
#[case::a_number("searches-number", json!(["title", "year"]))]
#[case::every_field("searches-every", json!(["title", "*"]))]
#[case::none_mapped("searches-unmapped", json!("nope"))]
#[case::a_boost_that_is_no_number("searches-no-number", json!("title^x"))]
#[tokio::test]
async fn queries_without_fields(#[case] name: &str, #[case] fields: Value) {
    let mut t = articles("default-field").await;
    let body = json!({"index.query.default_field": fields}).to_string();
    t.setup("PUT", SETTINGS, &body).await;

    let path = "/{index}/_search?filter_path=hits.hits._id,hits.hits._score,hits.hits.highlight,error.root_cause";
    for text in ["nine", "7", "body:nine two"] {
        for kind in ["query_string", "simple_query_string", "multi_match"] {
            let search = json!({
                "query": {kind: {"query": text}},
                "sort": ["_score", {"_id": "asc"}],
                "track_scores": true,
                "highlight": {"fields": {"title": {}, "body": {}, "by.name": {}}},
            });
            t.send("POST", path, Some(&search.to_string())).await;
        }
    }
    t.send("GET", &format!("{path}&q=nine"), None).await;
    t.send(
        "GET",
        "/{index}/_count?q=two&filter_path=count,error.root_cause",
        None,
    )
    .await;

    assert_json_snapshot!(name, t.finish().await);
}

/// Each is shown as it was given, and until then as a default.
#[tokio::test]
async fn settings_are_shown_as_given() {
    let mut t = articles("shown-settings").await;
    let names = "index.query.default_field,index.highlight.*,index.max_refresh*,index.max_script*";
    let show = format!("/{{index}}/_settings/{names}?include_defaults=true&flat_settings=true");
    t.send("GET", &show, None).await;
    let given = [
        json!({"query.default_field": ["title", "body"], "max_script_fields": 5}),
        json!({"query": {"default_field": "title,body"}, "highlight": {"max_analyzed_offset": "10"}}),
        json!({"query.default_field": [5], "max_refresh_listeners": 0}),
        json!({"query.default_field": null, "max_script_fields": null}),
    ];
    for settings in given {
        t.send("PUT", SETTINGS, Some(&settings.to_string())).await;
        t.send("GET", &show, None).await;
    }
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn values_that_are_refused() {
    let mut t = articles("refused-settings").await;
    let given = [
        json!({"max_script_fields": -1}),
        json!({"max_script_fields": "x"}),
        json!({"max_script_fields": 2_147_483_648_u32}),
        json!({"max_refresh_listeners": -1}),
        json!({"max_refresh_listeners": 1.5}),
        json!({"highlight.max_analyzed_offset": 0}),
        json!({"query.default_field": {"x": 1}}),
    ];
    for settings in given {
        t.send("PUT", SETTINGS, Some(&settings.to_string())).await;
    }
    assert_json_snapshot!(t.finish().await);
}
