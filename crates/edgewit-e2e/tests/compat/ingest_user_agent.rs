//! The `user_agent` ingest processor, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/user-agent/>

use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    ingest_processors::simulate,
};

/// One string made from each of the 1,103 expressions, with OpenSearch's fields for it under `"ecs": false`.
const RECORDED: &str =
    include_str!("../../../edgewit-core/src/ingest/processor/user_agent/tests/opensearch.jsonl");

const CHROME: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_9_2) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/33.0.1750.149 Safari/537.36";
const FIREFOX: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0";

#[tokio::test]
async fn every_expression_reads_its_string_as_opensearch_does() {
    let recorded: Vec<Value> = RECORDED
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let docs: Vec<Value> = recorded
        .iter()
        .map(|fields| json!({"_source": {"a": fields["a"]}}))
        .collect();
    let body = json!({
        "pipeline": {"processors": [{"user_agent": {"field": "a", "target_field": "out", "ecs": false}}]},
        "docs": docs,
    });
    let answer = ok(
        "POST",
        "/_ingest/pipeline/_simulate",
        Some(&body.to_string()),
    )
    .await;
    let answers = answer["docs"].as_array().unwrap();
    assert_eq!(answers.len(), recorded.len());
    for (mut expected, got) in recorded.into_iter().zip(answers) {
        let text = expected.as_object_mut().unwrap().remove("a");
        assert_eq!(got["doc"]["_source"]["out"], expected, "{text:?}");
    }
}

#[tokio::test]
async fn user_agent_writes_the_fields_opensearch_writes() {
    let cases = [
        (
            json!({"field": "a"}),
            json!({"a": CHROME}),
            Ok(
                json!({"a": CHROME, "user_agent": {"name": "Chrome", "original": CHROME, "version": "33.0.1750.149",
                "os": {"name": "Mac OS X", "version": "10.9.2", "full": "Mac OS X 10.9.2"}, "device": {"name": "Mac"}}}),
            ),
        ),
        (
            json!({"field": "a", "target_field": "x.y", "properties": ["Name", "VERSION", "major"]}),
            json!({"a": FIREFOX}),
            Ok(json!({"a": FIREFOX, "x": {"y": {"name": "Firefox", "version": "121.0."}}})),
        ),
        (
            json!({"field": "a"}),
            json!({"a": "foo"}),
            Ok(
                json!({"a": "foo", "user_agent": {"name": "Other", "original": "foo", "device": {"name": "Other"}}}),
            ),
        ),
        (
            json!({"field": "a", "ignore_missing": true}),
            json!({"b": 1}),
            Ok(json!({"b": 1})),
        ),
        (
            json!({"field": "a"}),
            json!({"a": null}),
            Err("field [a] is null, cannot parse user-agent."),
        ),
    ];
    for (options, source, expected) in cases {
        assert_eq!(
            simulate(&json!({"user_agent": options}), &source).await,
            expected.map_err(str::to_owned),
            "{options} on {source}"
        );
    }
}

#[tokio::test]
async fn wrong_options_of_user_agent_are_refused_as_opensearch_refuses_them() {
    let cases = [
        (
            json!({"field": "a", "regex_file": "x.yml"}),
            "[regex_file] regex file [x.yml] doesn't exist (has to exist at node startup)",
        ),
        (
            json!({"field": "a", "properties": ["foo"]}),
            "[properties] illegal property value [foo]. valid values are [NAME, MAJOR, MINOR, PATCH, OS, OS_NAME, OS_MAJOR, \
             OS_MINOR, DEVICE, BUILD, ORIGINAL, VERSION]",
        ),
    ];
    for (options, reason) in cases {
        let body = json!({"processors": [{"user_agent": options}]}).to_string();
        assert_eq!(
            refused("PUT", "/_ingest/pipeline/user-agent-refused", Some(&body)).await,
            (400, "parse_exception".to_owned(), reason.to_owned())
        );
    }
}
