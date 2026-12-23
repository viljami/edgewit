//! Pipelines: their bodies and how they run.

use serde_json::{Value, json};

use super::{
    Pipeline,
    geo::Databases,
    processor::tests::document,
    processor::{Env, Flow},
};

fn refusal(body: &Value) -> String {
    Pipeline::parse("p", body, &Databases::default())
        .map_or_else(|error| error.reason, |_| String::new())
}

#[test]
fn a_pipeline_needs_processors_and_known_options() {
    assert_eq!(
        refusal(&json!({})),
        "[processors] required property is missing"
    );
    assert_eq!(
        refusal(&json!({"processors": {"set": {}}})),
        "[processors] property isn't a list, but of type [java.util.HashMap]"
    );
    assert_eq!(
        refusal(&json!({"processors": [], "_meta": {}})),
        "pipeline [p] doesn't support one or more provided configuration parameters [_meta]"
    );
    assert_eq!(
        refusal(&json!({"description": "d", "version": 3, "processors": []})),
        ""
    );
}

#[test]
fn the_pipeline_on_failure_handles_what_its_processors_did_not() {
    let pipeline = Pipeline::parse(
        "p",
        &json!({"processors": [{"remove": {"field": "q", "tag": "t"}}],
                "on_failure": [{"set": {"field": "e", "value": "{{_ingest.on_failure_processor_tag}} {{_ingest.on_failure_message}}"}}]}),
        &Databases::default(),
    )
    .unwrap();
    let lookup = |_: &str| None;
    let mut env = Env {
        pipelines: &lookup,
        running: Vec::new(),
        trace: None,
    };
    let mut doc = document(&json!({}));
    assert_eq!(
        pipeline.run("p", &mut doc, &mut env).ok(),
        Some(Flow::Continue)
    );
    assert_eq!(doc.ctx()["e"], json!("t field [q] doesn't exist"));
    // The running pipeline's id is gone once it ends.
    assert!(doc.ingest().get("pipeline").is_none());
}
