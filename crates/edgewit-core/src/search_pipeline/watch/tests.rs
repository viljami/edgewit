use serde_json::{Map, Value, json};

use super::Watch;
use crate::{
    ingest::models::Models,
    search_pipeline::{Context, Pipeline, State},
};

/// What `verbose_pipeline` shows of a search with the pipeline `body`, without the times.
fn shown(body: &Value) -> Option<Value> {
    let pipeline = Pipeline::parse("p", body, None).unwrap();
    let mut search = json!({"size": 1}).as_object().unwrap().clone();
    let mut state = State::routed(None, Watch::new(true));
    pipeline.before(&mut search, &mut state, 0).unwrap();
    let mut watch = state.watch.after();
    let mut context = Context {
        state: &state,
        search: &Map::new(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut watch,
    };
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": 1}}]}});
    pipeline.after(&mut answer, &mut context, 0).unwrap();
    let mut shown = watch.shown()?;
    for processor in shown.as_array_mut().unwrap() {
        assert!(processor["duration_millis"].take().is_u64());
        processor.as_object_mut().unwrap().remove("duration_millis");
    }
    Some(shown)
}

#[test]
fn it_shows_what_each_processor_was_given_and_left() {
    let shown = shown(&json!({
        "request_processors": [{"oversample": {"sample_factor": 2, "tag": "twice"}}],
        "response_processors": [
            {"rename_field": {"field": "a", "target_field": "b"}},
            {"truncate_hits": {"target_size": 0}},
        ],
    }));

    let hit = |field: &str| json!([{"_id": "1", "_source": {field: 1}}]);
    assert_eq!(
        shown.unwrap(),
        json!([
            {
                "processor_name": "oversample", "tag": "twice", "status": "success",
                "input_data": {"size": 1}, "output_data": {"size": 2},
            },
            {
                "processor_name": "rename_field", "status": "success",
                "input_data": hit("a"), "output_data": hit("b"),
            },
            {
                "processor_name": "truncate_hits", "status": "success",
                "input_data": hit("b"), "output_data": [],
            },
        ])
    );
}

#[test]
fn a_failure_is_shown_and_the_next_goes_on() {
    let shown = shown(&json!({"response_processors": [
        {"rename_field": {"field": "zz", "target_field": "b"}},
        {"rename_field": {"field": "a", "target_field": "b"}},
    ]}));

    let shown = shown.unwrap();
    assert_eq!(shown[0]["status"], "fail");
    assert_eq!(shown[0]["error"], "Document with id 1 is missing field zz");
    assert_eq!(shown[0]["output_data"], Value::Null);
    assert_eq!(shown[1]["status"], "success");
}

#[test]
fn a_pipeline_without_processors_shows_nothing() {
    assert_eq!(shown(&json!({})), None);
}
