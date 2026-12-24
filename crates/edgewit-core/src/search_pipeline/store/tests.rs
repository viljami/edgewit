use serde_json::json;

use super::*;

#[test]
fn pipelines_are_there_after_a_restart_and_what_another_node_wrote_after_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let pipelines = Pipelines::new(dir.path());
    let body = json!({"response_processors": [{"truncate_hits": {"target_size": 1}}]});
    pipelines.put("a", body.clone()).unwrap();
    let other = Pipelines::new(dir.path());
    assert_eq!(
        other.get(None).unwrap(),
        Map::from_iter([("a".to_owned(), body)])
    );
    other.put("b", json!({})).unwrap();
    assert!(pipelines.pipeline("b").is_err());
    pipelines.reload();
    assert!(pipelines.pipeline("b").is_ok());
}

#[test]
fn a_pipeline_that_is_refused_leaves_the_one_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let pipelines = Pipelines::new(dir.path());
    pipelines.put("a", json!({"version": 1})).unwrap();
    pipelines.put("a", json!({"bogus": 1})).unwrap_err();
    assert_eq!(
        pipelines.get(Some("a")).unwrap()["a"],
        json!({"version": 1})
    );
}
