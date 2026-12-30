use serde_json::{Map, Value, json};

use crate::{
    ingest::models::Models,
    search_pipeline::{AD_HOC, Context, Pipeline, State, Watch, store::Pipelines},
};

fn stats(count: u64, failed: u64) -> Value {
    json!({"count": count, "time_in_millis": 0, "current": 0, "failed": failed})
}

/// `pipelines` with the pipeline `p`.
fn stored(body: &Value) -> (tempfile::TempDir, Pipelines) {
    let dir = tempfile::tempdir().unwrap();
    let pipelines = Pipelines::new(dir.path());
    pipelines.put("p", body.clone()).unwrap();
    (dir, pipelines)
}

/// Runs a search with `pipeline`, and says whether both halves went well.
fn run(pipeline: &Pipeline) -> [bool; 2] {
    let mut search = json!({"size": 1}).as_object().unwrap().clone();
    let mut state = State::default();
    let before = pipeline.before(&mut search, &mut state, 0).is_ok();
    let mut context = Context {
        state: &state,
        search: &Map::new(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": 1}}]}});
    [before, pipeline.after(&mut answer, &mut context, 0).is_ok()]
}

/// The stats without the times, which are not the same twice.
fn shown(pipelines: &Pipelines) -> Value {
    fn timeless(value: &mut Value) {
        if let Some(time) = value.get_mut("time_in_millis") {
            *time = json!(0);
        }
        match value {
            Value::Object(fields) => fields.values_mut().for_each(timeless),
            Value::Array(items) => items.iter_mut().for_each(timeless),
            _ => {}
        }
    }
    let mut stats = pipelines.stats().unwrap();
    timeless(&mut stats);
    stats
}

#[test]
fn each_processor_of_a_stored_pipeline_is_counted() {
    let (_dir, pipelines) = stored(&json!({
        "request_processors": [{"oversample": {"sample_factor": 2, "tag": "twice"}}],
        "response_processors": [
            {"rename_field": {"field": "zz", "target_field": "y", "ignore_failure": true}},
            {"rename_field": {"field": "zz", "target_field": "y", "tag": "again"}},
            {"truncate_hits": {}},
        ],
    }));

    assert_eq!(run(&pipelines.pipeline("p").unwrap()), [true, false]);

    let of = |name: &str, kind: &str, stats: Value| json!({name: {"type": kind, "stats": stats}});
    let shown = shown(&pipelines);
    assert_eq!(shown["total_request"], stats(1, 0));
    assert_eq!(shown["total_response"], stats(1, 1));
    assert_eq!(
        shown["pipelines"],
        json!({"p": {
            "request": stats(1, 0),
            "response": stats(1, 1),
            "request_processors": [of("oversample:twice", "oversample", stats(1, 0))],
            "response_processors": [
                of("rename_field", "rename_field", stats(1, 1)),
                of("rename_field:again", "rename_field", stats(1, 1)),
                of("truncate_hits", "truncate_hits", stats(0, 0)),
            ],
        }})
    );
}

#[test]
fn a_half_without_processors_does_not_run() {
    let (_dir, pipelines) = stored(&json!({}));

    run(&pipelines.pipeline("p").unwrap());

    let shown = shown(&pipelines);
    assert_eq!(shown["total_request"], stats(0, 0));
    assert_eq!(shown["pipelines"]["p"]["response"], stats(0, 0));
}

#[test]
fn a_pipeline_of_a_search_is_in_the_totals_only() {
    let (_dir, pipelines) = stored(&json!({}));
    let body = json!({"request_processors": [{"oversample": {"sample_factor": 2}}]});

    run(&pipelines.parse(AD_HOC, &body).unwrap());

    let shown = shown(&pipelines);
    assert_eq!(shown["total_request"], stats(1, 0));
    let names = shown["pipelines"].as_object().unwrap().keys();
    assert_eq!(names.collect::<Vec<_>>(), ["p"]);
}

#[test]
fn a_changed_pipeline_keeps_the_counts_of_what_it_still_has() {
    let truncate = json!({"truncate_hits": {"target_size": 1}});
    let with = |more: Value| json!({"response_processors": [truncate, more]});
    let first = with(json!({"rename_field": {"field": "a", "target_field": "b"}}));
    let (_dir, pipelines) = stored(&first);
    run(&pipelines.pipeline("p").unwrap());

    let second = with(json!({"sort": {"field": "a"}}));
    pipelines.put("p", second).unwrap();
    let counted = shown(&pipelines)["pipelines"]["p"]["response_processors"].take();
    assert_eq!(counted[0]["truncate_hits"]["stats"], stats(1, 0));
    assert_eq!(counted[1]["sort"]["stats"], stats(0, 0));

    // What is gone starts again.
    pipelines.put("p", first).unwrap();
    let counted = shown(&pipelines)["pipelines"]["p"]["response_processors"].take();
    assert_eq!(counted[1]["rename_field"]["stats"], stats(0, 0));
}

#[test]
fn a_search_that_is_cancelled_no_longer_runs() {
    let (_dir, pipelines) = stored(&json!({"response_processors": [{"rerank": {
        "ml_opensearch": {"model_id": "m"}, "context": {"document_fields": ["a"]},
    }}]}));
    let pipeline = pipelines.pipeline("p").unwrap();
    let search = json!({"ext": {"rerank": {"query_context": {"query_text": "q"}}}});
    let mut watch = Watch::default();
    let mut context = Context {
        state: &State::default(),
        search: search.as_object().unwrap(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut watch,
    };
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": "x"}}]}});
    let waits = pipeline.after(&mut answer, &mut context, 0).unwrap();
    assert_eq!(waits, Some(0));

    assert_eq!(shown(&pipelines)["total_response"]["current"], json!(1));
    drop(watch);

    assert_eq!(shown(&pipelines)["total_response"], stats(0, 0));
}
