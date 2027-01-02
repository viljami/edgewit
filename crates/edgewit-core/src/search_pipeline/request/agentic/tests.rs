//! What a search is after its question was answered. The compat tests have what OpenSearch refuses, word for word.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{ingest::models::Request, search_pipeline::Pipeline};

fn translator(options: &Value) -> Result<Pipeline, String> {
    let steps = json!({"request_processors": [{"agentic_query_translator": options}]});
    Pipeline::parse("p", &steps, None).map_err(|refused| refused.reason)
}

/// `search` after an agent that says `said`, what that was asked, and what is left of it.
fn after(search: &Value, said: &Value) -> Result<(Value, Vec<Request>, State), IndexError> {
    let options = json!({"agent_id": "a", "embedding_model_id": "e"});
    let pipeline = translator(&options).expect("a pipeline");
    let mut search = search.as_object().expect("a search").clone();
    let mut state = State {
        indices: vec!["pumps".to_owned(), "valves".to_owned()],
        ..State::default()
    };
    let mut asked = Vec::new();
    let mut at = Some(0);
    while let Some(from) = at {
        at = pipeline.before(&mut search, &mut state, from)?;
        for request in state.models.requests() {
            asked.push(request.clone());
            state.models.answer(request, Ok(vec![said.clone()]));
        }
    }
    Ok((Value::Object(search), asked, state))
}

fn written(query: &str) -> Value {
    json!({"query": query, "steps": "I looked.", "memory": "m", "index": "valves"})
}

#[test]
fn the_query_of_the_agent_takes_the_place_of_the_search() {
    let search = json!({
        "query": {"agentic": {"query_text": "what leaks", "query_fields": ["t"], "memory_id": "m"}},
        "size": 3, "_source": ["t"], "ext": {"x": 1}, "sort": [],
    });
    let said = written(r#"{"size":5.0,"query":{"term":{"t":"a 5.0"}}}"#);
    let (search, asked, state) = after(&search, &said).expect("a search");
    let expected = json!({
        "query": {"term": {"t": "a 5"}}, "size": 5, "_source": ["t"], "ext": {"x": 1},
    });
    assert_eq!(search, expected);
    assert_eq!((asked.len(), asked[0].model.as_str()), (1, "a"));
    let question: Value = serde_json::from_str(&asked[0].texts[0]).expect("a question");
    let expected = json!({
        "question": "what leaks", "memory_id": "m", "indices": ["pumps", "valves"],
        "query_fields": "[\"t\"]", "embedding_model_id": "e",
    });
    assert_eq!(question, expected);
    assert_eq!(state.index.as_deref(), Some("valves"));
    let steps = state.written.expect("a query").steps;
    assert_eq!(steps.as_deref(), Some("I looked."));
}

#[test]
fn a_search_without_a_question_stays() {
    let search =
        json!({"query": {"bool": {"must": [{"agentic": {"query_text": "x"}}]}}, "size": 1});
    let (kept, asked, state) = after(&search, &written("{}")).expect("a search");
    assert_eq!(kept, search);
    assert!(asked.is_empty());
    assert_eq!(state.written, None);
}

#[rstest]
#[case::aggregations("aggs", json!({"a": {}}))]
#[case::sort("sort", json!(["t"]))]
#[case::filter("post_filter", json!({"match_all": {}}))]
#[case::collapse("collapse", json!({"field": "t"}))]
fn a_question_goes_with_nothing_that_its_answer_would_replace(
    #[case] name: &str,
    #[case] value: Value,
) {
    let mut search = json!({"query": {"agentic": {"query_text": "x"}}});
    search[name] = value;
    let refused = after(&search, &written("{}"))
        .map(|_| ())
        .expect_err("a refusal");
    let why = "Agentic search blocked - Invalid usage with other search features like aggregation, sort, filters, collapse - Agent ID: [a]";
    assert_eq!(refused.reason, why);
}

#[rstest]
#[case::unknown(
    r#"{"query":{"nope":{}}}"#.to_owned(),
    "Agentic search failed - Agent execution error - Agent ID: [a], Error: [unknown query [nope]]"
)]
#[case::no_json("{".to_owned(), "Agentic search failed - Parse error - Agent ID: [a], Error: ")]
#[case::too_long(
    format!(r#"{{"query":{{"match":{{"t":"{}"}}}}}}"#, "a".repeat(LONGEST_QUERY)),
    "Agentic search failed - Agent execution error - Agent ID: [a], Error: [Agentic search blocked - Response size exceeded limit - Agent ID: [a], Size: ["
)]
fn an_answer_that_is_no_search_is_an_error(#[case] query: String, #[case] why: &str) {
    let search = json!({"query": {"agentic": {"query_text": "x"}}});
    let refused = after(&search, &written(&query))
        .map(|_| ())
        .expect_err("a refusal");
    assert!(refused.reason.starts_with(why), "{}", refused.reason);
}

#[rstest]
#[case::blank(json!({"agent_id": " "}), "agent_id is required for agentic_query_translator processor")]
#[case::signs(json!({"agent_id": "a/b"}), "agent_id must contain only alphanumeric characters, hyphens, and underscores")]
#[case::long(json!({"agent_id": "a".repeat(LONGEST_ID + 1)}), "agent_id exceeds maximum length of 100 characters")]
#[case::no_model(json!({"agent_id": "a", "embedding_model_id": ""}), "embedding_model_id cannot be empty or whitespace-only")]
#[case::signs_of_a_model(json!({"agent_id": "a", "embedding_model_id": "?"}), "embedding_model_id must contain only alphanumeric characters, hyphens, and underscores")]
fn what_is_no_id_is_refused(#[case] options: Value, #[case] why: &str) {
    assert_eq!(translator(&options).err().as_deref(), Some(why));
}

#[test]
fn an_id_has_at_most_100_characters() {
    assert!(translator(&json!({"agent_id": "a".repeat(LONGEST_ID)})).is_ok());
}

#[rstest]
#[case::size("[5.0,-2.00]", "[5,-2]")]
#[case::fraction("[5.05,1.50]", "[5.05,1.50]")]
#[case::power("[5.0e3,5.0E3]", "[5.0e3,5.0E3]")]
#[case::version("1.5.0 v1.0", "1.5.0 v1.0")]
fn whole_numbers_lose_their_fraction(#[case] query: &str, #[case] expected: &str) {
    assert_eq!(whole_numbers(query), expected);
}
