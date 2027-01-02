use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    ingest::models::Models,
    search_pipeline::{Context, Pipeline, State, Watch, asked::Written},
};

fn shown(options: &Value, written: Option<Written>, mut answer: Value) -> Value {
    let steps = json!({"response_processors": [{"agentic_context": options}]});
    let pipeline = Pipeline::parse("p", &steps, None).expect("a pipeline");
    let state = State {
        written,
        ..State::default()
    };
    let mut context = Context {
        state: &state,
        search: &Map::new(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    pipeline
        .after(&mut answer, &mut context, 0)
        .expect("an answer");
    answer
}

fn written(memory: Option<&str>) -> Written {
    Written {
        query: "{}".to_owned(),
        steps: Some("I looked.".to_owned()),
        memory: memory.map(str::to_owned),
        index: None,
    }
}

#[rstest]
#[case::nothing(json!({}), None, json!({}))]
#[case::a_conversation(json!({}), Some("m"), json!({"ext": {"memory_id": "m"}}))]
#[case::the_steps(json!({"agent_steps_summary": true}), None, json!({"ext": {"agent_steps_summary": "I looked."}}))]
#[case::the_query(json!({"dsl_query": true}), None, json!({"ext": {"dsl_query": "{}"}}))]
fn an_answer_shows_what_is_wanted(
    #[case] options: Value,
    #[case] memory: Option<&str>,
    #[case] expected: Value,
) {
    assert_eq!(shown(&options, Some(written(memory)), json!({})), expected);
}

#[test]
fn what_an_answer_has_stays() {
    let options = json!({"dsl_query": true});
    let answer = json!({"ext": {"x": 1}});
    assert_eq!(shown(&options, None, answer.clone()), answer);
    let both = json!({"ext": {"x": 1, "dsl_query": "{}"}});
    assert_eq!(shown(&options, Some(written(None)), answer), both);
}
