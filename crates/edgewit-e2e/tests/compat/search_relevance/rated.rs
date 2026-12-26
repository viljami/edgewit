//! Judgments by a language model, as far as they go without one, and schedules of experiments.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{asked, configuration, done, put, query_set, shop};

fn reason(answer: &Value) -> &str {
    answer["error"]["reason"].as_str().unwrap_or_default()
}

#[rstest]
#[case::no_model(json!({"modelId": null}), "modelId is required for LLM_JUDGMENT")]
#[case::few_tokens(json!({"tokenLimit": 5}), "TokenLimit must be between 1000 and 500000, got: 5")]
#[case::a_template_without_hits(
    json!({"promptTemplate": "{{queryText}}"}),
    "Prompt template must include either {{hits}} or {{results}} placeholder to provide documents for rating. Example: 'Query: {{queryText}}\\n\\nDocuments: {{hits}}'"
)]
#[case::a_template_without_the_query(
    json!({"promptTemplate": "{{hits}}"}),
    "Prompt template must include either {{queryText}} or {{searchText}} placeholder to provide the search query. Example: 'Query: {{queryText}}\\n\\nDocuments: {{hits}}'"
)]
#[case::another_scale(
    json!({"llmJudgmentRatingType": "STARS"}), "Invalid RatingType: 'STARS'. Valid values are: SCORE0_1, RELEVANT_IRRELEVANT"
)]
#[case::a_query_set_that_is_not_there(json!({"querySetId": "nope"}), "QuerySet [nope] does not exist")]
#[case::a_judgment_that_is_not_there(json!({"existingJudgments": ["nope"]}), "Existing judgment [nope] does not exist")]
#[tokio::test]
async fn a_model_is_not_asked(#[case] given: Value, #[case] why: &str) {
    let mut judgment = json!({
        "name": "rated", "type": "LLM_JUDGMENT", "modelId": "m", "size": 3,
        "querySetId": query_set(&["a"]).await,
        "searchConfigurationList": [configuration(&shop().await, "{}").await],
    });
    for (name, value) in given.as_object().expect("fields") {
        judgment[name] = value.clone();
    }
    let (status, answer) = asked("PUT", "/judgments", Some(&judgment)).await;
    assert_eq!((status, reason(&answer)), (StatusCode::BAD_REQUEST, why));
}

/// A judgment by hand.
async fn by_hand() -> String {
    let ratings = json!([{"query": "a", "ratings": [{"docId": "1", "rating": 1}]}]);
    let judgment =
        json!({"name": "by hand", "type": "IMPORT_JUDGMENT", "judgmentRatings": ratings});
    let id = put("PUT", "/judgments", &judgment, "judgment_id").await;
    done(&format!("/judgments/{id}")).await;
    id
}

#[tokio::test]
async fn only_ratings_of_a_model_are_corrected() {
    let id = by_hand().await;
    let ratings = json!([{"query": "a", "ratings": [{"docId": "1", "rating": 0.5}]}]);
    let given = json!({"judgmentRatings": ratings});
    let (status, answer) = asked("PUT", &format!("/judgments/{id}"), Some(&given)).await;
    let why = "Rating update is only supported for LLM_JUDGMENT type";
    assert_eq!((status, reason(&answer)), (StatusCode::BAD_REQUEST, why));
    let (status, answer) = asked("POST", &format!("/judgments/{id}/_retry"), None).await;
    let why = "Retry is only supported for LLM_JUDGMENT type";
    assert_eq!((status, reason(&answer)), (StatusCode::BAD_REQUEST, why));
}

#[rstest]
#[case::nothing(json!({}), "judgmentRatings is required")]
#[case::no_ratings(json!({"judgmentRatings": []}), "at least one rating is required")]
#[case::no_id(
    json!({"judgmentRatings": [{"query": "a", "ratings": [{"rating": 1}]}]}), "each rating must have a query, docId and rating"
)]
#[case::above_the_scale(
    json!({"judgmentRatings": [{"query": "a", "ratings": [{"docId": "1", "rating": 7}]}]}),
    "Validation Failed: 1: rating '7' for docId 1 must be a number between 0 and 1;"
)]
#[tokio::test]
async fn corrections_that_cannot_be_used(#[case] given: Value, #[case] why: &str) {
    let (status, answer) = asked("PUT", "/judgments/nope", Some(&given)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer.as_str().unwrap_or_else(|| reason(&answer)), why);
}

#[tokio::test]
async fn an_experiment_has_a_schedule_until_that_is_deleted() {
    let index = shop().await;
    let configurations = [
        configuration(&index, "{}").await,
        configuration(&index, "{}").await,
    ];
    let experiment = json!({
        "type": "PAIRWISE_COMPARISON", "size": 2, "querySetId": query_set(&["a"]).await,
        "searchConfigurationList": configurations,
    });
    let id = put("PUT", "/experiments", &experiment, "experiment_id").await;
    done(&format!("/experiments/{id}")).await;
    let wrong = json!({"experimentId": id, "cronExpression": "each day"});
    let (status, answer) = asked("POST", "/experiments/schedule", Some(&wrong)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(reason(&answer).starts_with("failed to parse cron expression."));
    let schedule = json!({"experimentId": id, "cronExpression": "0 3 1 1 *"});
    let (status, answer) = asked("POST", "/experiments/schedule", Some(&schedule)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, json!({"job_id": id, "job_result": "CREATED"}));
    let path = format!("/experiments/schedule/{id}");
    let job = done(&path).await;
    let cron = json!({"cron": {"expression": "0 3 1 1 *", "timezone": "UTC"}});
    assert_eq!(job["schedule"], cron);
    assert_eq!(job["enabled"], true);
    let (status, _) = asked("DELETE", &path, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = asked("GET", &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
