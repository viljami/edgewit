//! `drop`, `fail` and `pipeline`.

use serde_json::json;

use super::super::tests::{refusal, run_with};

#[test]
fn fail_fails_with_its_message() {
    let out = run_with(
        &json!([{"fail": {"message": "bad {{a}}"}}]),
        &json!({"a": 1}),
        &[],
    );
    assert_eq!(out, Err("bad 1".to_owned()));
    assert_eq!(
        refusal(&json!({"fail": {}})),
        "[message] required property is missing"
    );
}

#[test]
fn pipeline_runs_a_stored_pipeline_by_a_templated_name() {
    let inner = json!({"processors": [{"set": {"field": "in", "value": "{{_ingest.pipeline}}"}}]});
    let out = run_with(
        &json!([{"pipeline": {"name": "{{p}}"}}]),
        &json!({"p": "inner"}),
        &[("inner", inner)],
    );
    assert_eq!(
        out,
        Ok(Some(
            json!({"_index": "logs", "_id": "1", "p": "inner", "in": "inner"})
        ))
    );
}

#[test]
fn pipeline_refuses_a_missing_pipeline_and_a_cycle() {
    let out = run_with(&json!([{"pipeline": {"name": "nope"}}]), &json!({}), &[]);
    assert_eq!(
        out,
        Err("Pipeline processor configured for non-existent pipeline [nope]".to_owned())
    );
    let cycle = json!({"processors": [{"pipeline": {"name": "cyc"}}]});
    let out = run_with(
        &json!([{"pipeline": {"name": "cyc"}}]),
        &json!({}),
        &[("cyc", cycle)],
    );
    assert_eq!(out, Err("Cycle detected for pipeline: cyc".to_owned()));
}
