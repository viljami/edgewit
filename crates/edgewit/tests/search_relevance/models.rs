//! Judgments that a language model makes.

use std::sync::{Arc, Mutex};

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::setup::{API, App, app};

/// What the model does.
#[derive(Default)]
struct Mood {
    /// The id of a document that it leaves out.
    forgets: Option<&'static str>,
    is_down: bool,
    /// The texts that it was sent.
    heard: Vec<String>,
}

struct Shop {
    app: App,
    mood: Arc<Mutex<Mood>>,
}

/// Rates by what the documents have in them: a hat is good.
async fn rate(
    State(mood): State<Arc<Mutex<Mood>>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let mut mood = mood.lock().expect("a lock");
    let text = body["messages"][1]["content"].as_str().unwrap_or_default();
    mood.heard.push(text.to_owned());
    if mood.is_down {
        return Err(StatusCode::BAD_REQUEST);
    }
    let hits = text.split_once("Hits: ").map_or("[]", |(_, hits)| hits);
    let hits: Vec<Value> = serde_json::from_str(hits).unwrap_or_default();
    let ratings = hits.iter().filter_map(|hit| {
        let id = hit["id"].as_str()?;
        let is_good = hit["source"].as_str()?.contains("hat");
        let forgotten = mood.forgets.is_some_and(|forgets| id.ends_with(forgets));
        let score = if is_good { 1.0 } else { 0.25 };
        (!forgotten).then(|| json!({"id": id, "rating_score": score}))
    });
    let said = json!({"ratings": ratings.collect::<Value>()}).to_string();
    Ok(Json(json!({"choices": [{"message": {"content": said}}]})))
}

/// The shop with the model `rater`.
#[fixture]
async fn shop(#[future(awt)] app: App) -> Shop {
    let mood = Arc::new(Mutex::new(Mood::default()));
    let models = Router::new()
        .route("/rate", post(rate))
        .with_state(Arc::clone(&mood));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let url = format!("http://{}/rate", listener.local_addr().expect("an address"));
    tokio::spawn(async move { axum::serve(listener, models).await });
    let settings = json!({"transient": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    app.ok("PUT /_cluster/settings", Some(settings)).await;
    let connector = json!({
        "connector_id": "c", "name": "rater", "description": "Rates", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": url,
            "headers": {"Authorization": "Bearer ${credential.key}"},
            "request_body": "{\"messages\": ${parameters.messages}}",
        }],
    });
    app.ok("POST /_plugins/_ml/connectors/_create", Some(connector))
        .await;
    let model = json!({
        "name": "rater", "model_id": "rater", "function_name": "remote", "connector_id": "c",
    });
    app.ok("POST /_plugins/_ml/models/_register", Some(model))
        .await;
    Shop { app, mood }
}

const ALL: &str = r#"{"query":{"match_all":{}},"sort":["name.keyword"]}"#;

impl Shop {
    fn mood(&self, change: impl FnOnce(&mut Mood)) {
        change(&mut self.mood.lock().expect("a lock"));
    }

    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut self.mood.lock().expect("a lock").heard)
    }

    /// A judgment of everything for `query`, with `more` in the request.
    async fn judged(&self, query: Value, more: Value) -> String {
        let set = json!({"name": "words", "querySetQueries": [query]});
        let mut judgment = json!({
            "name": "rated", "type": "LLM_JUDGMENT", "modelId": "rater", "size": 5,
            "querySetId": self.app.put("query_sets", set).await,
            "searchConfigurationList": [self.app.configuration(ALL).await],
        });
        for (name, value) in more.as_object().expect("an object") {
            judgment[name] = value.clone();
        }
        self.app.put("judgments", judgment).await
    }

    async fn done(&self, id: &str) -> Value {
        for _ in 0..200 {
            let judgment = self.app.done(&format!("judgments/{id}")).await;
            if judgment["status"] != "RETRYING" {
                return judgment;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the retry takes too long");
    }
}

fn rated(ratings: &[(&str, &str)]) -> Value {
    let ratings = ratings.iter();
    ratings
        .map(|(id, rating)| json!({"docId": id, "rating": rating}))
        .collect()
}

#[rstest]
#[tokio::test]
async fn a_model_rates_the_hits(#[future(awt)] shop: Shop) {
    let id = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    let judgment = shop.done(&id).await;
    assert_eq!(judgment["status"], "COMPLETED", "{judgment}");
    let ratings = rated(&[("1", "1.0"), ("2", "0.25")]);
    assert_eq!(
        judgment["judgmentRatings"],
        json!([{"query": "hat", "ratings": ratings}])
    );
    assert_eq!(judgment["metadata"]["totalQueries"], 1);
    assert_eq!(judgment["metadata"]["failedQueries"], 0);
    let sent = r#"SearchText: hat; Hits: [{"id":"shop::1","source":"{\"name\":\"hat\"}"},{"id":"shop::2","source":"{\"name\":\"shoe\"}"}]"#;
    assert_eq!(shop.heard(), [sent]);
}

#[rstest]
#[tokio::test]
async fn an_experiment_uses_the_ratings_of_a_model(#[future(awt)] shop: Shop) {
    let query = json!({"queryText": "hat", "brand": "a"});
    let judgment = shop.judged(query, json!({})).await;
    let judged = shop.done(&judgment).await;
    assert_eq!(
        judged["judgmentRatings"][0]["query"],
        "hat#{\"brand\":\"a\"}"
    );
    let experiment = json!({
        "type": "POINTWISE_EVALUATION", "size": 2, "querySetId": shop.app.set(&["hat"]).await,
        "searchConfigurationList": [shop.app.configuration(ALL).await], "judgmentList": [judgment],
    });
    let id = shop.app.put("experiments", experiment).await;
    shop.app.done(&format!("experiments/{id}")).await;
    let found = shop
        .app
        .ok("POST /search-relevance-evaluation-result/_search", None)
        .await;
    let metrics = found["hits"]["hits"][0]["_source"]["metrics"].as_array();
    let coverage = metrics.expect("metrics").iter();
    let mut coverage = coverage.filter(|metric| metric["metric"] == "Coverage@2");
    assert_eq!(coverage.next().expect("the coverage")["value"], 1.0);
}

#[rstest]
#[tokio::test]
async fn the_request_says_what_the_model_sees(#[future(awt)] shop: Shop) {
    shop.app
        .ok(
            "PUT /shop/_doc/3?refresh=true",
            Some(json!({"name": "vest", "price": 5})),
        )
        .await;
    let more = json!({
        "contextFields": ["price"], "promptTemplate": "{{referenceAnswer}} {{queryText}} Hits: {{hits}}",
    });
    let query = json!({"queryText": "hat", "referenceAnswer": "a cap"});
    shop.done(&shop.judged(query, more).await).await;
    let heard = shop.heard().remove(0);
    assert!(heard.starts_with("a cap hat Hits: "), "{heard}");
    assert!(heard.contains(r#""source":"{\"price\":5}""#), "{heard}");
    assert!(!heard.contains("vest"), "{heard}");
}

#[rstest]
#[tokio::test]
async fn vectors_are_not_shown_to_the_model(#[future(awt)] shop: Shop) {
    let mapping = json!({"properties": {"v": {"type": "knn_vector", "dimension": 2}}});
    shop.app.ok("PUT /shop/_mapping", Some(mapping)).await;
    let document = json!({"name": "vest", "v": [1, 2]});
    shop.app
        .ok("PUT /shop/_doc/3?refresh=true", Some(document))
        .await;
    let id = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    shop.done(&id).await;
    let heard = shop.heard().remove(0);
    assert!(
        heard.contains(r#""source":"{\"name\":\"vest\"}""#),
        "{heard}"
    );
}

#[rstest]
#[tokio::test]
async fn ratings_of_another_judgment_are_taken_over(#[future(awt)] shop: Shop) {
    shop.mood(|mood| mood.forgets = Some("::2"));
    let first = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    shop.done(&first).await;
    shop.mood(|mood| mood.forgets = None);
    shop.heard();
    let more = json!({"existingJudgments": [first]});
    let second = shop.judged(json!({"queryText": "hat"}), more).await;
    let judgment = shop.done(&second).await;
    let ratings = rated(&[("1", "1.0"), ("2", "0.25")]);
    assert_eq!(judgment["judgmentRatings"][0]["ratings"], ratings);
    let heard = shop.heard();
    assert_eq!(heard.len(), 1);
    assert!(!heard[0].contains("shop::1"), "{heard:?}");
}

#[rstest]
#[case::another_scale(json!({"llmJudgmentRatingType": "RELEVANT_IRRELEVANT"}), "uses rating type SCORE0_1 and cannot be reused in a RELEVANT_IRRELEVANT judgment; the rating scales are not comparable")]
#[case::another_index(json!({"index": "other"}), "was generated for a different target index and cannot be reused. Requested index(es): [other], existing judgment index(es): [shop]")]
#[tokio::test]
async fn a_judgment_of_something_else_is_not_taken_over(
    #[future(awt)] shop: Shop,
    #[case] mut more: Value,
    #[case] why: &str,
) {
    let first = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    shop.done(&first).await;
    if more["index"] == "other" {
        shop.app.ok("PUT /other", None).await;
        let configuration = json!({"name": "o", "index": "other", "query": ALL});
        let id = shop.app.put("search_configurations", configuration).await;
        more = json!({"searchConfigurationList": [id]});
    }
    let mut judgment = json!({
        "name": "rated", "type": "LLM_JUDGMENT", "modelId": "rater", "size": 5, "existingJudgments": [first],
        "querySetId": shop.app.set(&["hat"]).await,
        "searchConfigurationList": [shop.app.configuration(ALL).await],
    });
    for (name, value) in more.as_object().expect("an object") {
        judgment[name] = value.clone();
    }
    let (status, answer) = shop
        .app
        .call(&format!("PUT {API}/judgments"), Some(judgment))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let expected = format!("Existing judgment [{first}] {why}");
    assert_eq!(answer["error"]["reason"], expected);
}

#[rstest]
#[tokio::test]
async fn what_failed_is_rated_again(#[future(awt)] shop: Shop) {
    shop.mood(|mood| mood.is_down = true);
    let id = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    let judgment = shop.done(&id).await;
    assert_eq!(judgment["status"], "COMPLETED");
    let failures = json!([{"docId": "1"}, {"docId": "2"}]);
    assert_eq!(judgment["judgmentRatings"][0]["failures"], failures);
    let why = &judgment["metadata"]["lastFailureReason"];
    assert!(why.as_str().is_some_and(|why| why.contains("400")), "{why}");
    shop.mood(|mood| mood.is_down = false);
    let answer = shop
        .app
        .ok(&format!("POST {API}/judgments/{id}/_retry"), None)
        .await;
    let expected = json!({
        "judgment_id": id, "status": "RETRYING", "message": "Retrying failed documents",
    });
    assert_eq!(answer, expected);
    let judgment = shop.done(&id).await;
    let ratings = rated(&[("1", "1.0"), ("2", "0.25")]);
    let expected = json!([{"query": "hat", "ratings": ratings}]);
    assert_eq!(judgment["judgmentRatings"], expected);
    assert_eq!(judgment["metadata"]["lastFailureReason"], Value::Null);
    let again = format!("POST {API}/judgments/{id}/_retry");
    let (status, answer) = shop.app.call(&again, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], "No failed documents to retry");
}

#[rstest]
#[tokio::test]
async fn a_document_that_is_gone_cannot_be_rated_again(#[future(awt)] shop: Shop) {
    shop.mood(|mood| mood.forgets = Some("::2"));
    let id = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    shop.done(&id).await;
    shop.app.ok("DELETE /shop/_doc/2", None).await;
    shop.app
        .ok(&format!("POST {API}/judgments/{id}/_retry"), None)
        .await;
    let judgment = shop.done(&id).await;
    assert_eq!(judgment["status"], "ERROR");
    let why = "Cannot retry: document(s) no longer exist in index [shop]: [2]";
    assert_eq!(judgment["metadata"]["error"], why);
    let ratings = rated(&[("1", "1.0")]);
    assert_eq!(judgment["judgmentRatings"][0]["ratings"], ratings);
}

#[rstest]
#[tokio::test]
async fn people_correct_a_model(#[future(awt)] shop: Shop) {
    shop.mood(|mood| mood.forgets = Some("::2"));
    let id = shop.judged(json!({"queryText": "hat"}), json!({})).await;
    shop.done(&id).await;
    let path = format!("PUT {API}/judgments/{id}");
    let ratings = json!([{"docId": "1", "rating": 0.5}, {"docId": "2", "rating": "0"}]);
    let corrected = json!({"judgmentRatings": [{"query": "hat", "ratings": ratings}]});
    let answer = shop.app.ok(&path, Some(corrected)).await;
    assert_eq!(answer, json!({"judgment_id": id, "result": "updated"}));
    let judgment = shop.done(&id).await;
    let ratings = rated(&[("1", "0.5"), ("2", "0")]);
    assert_eq!(judgment["judgmentRatings"][0]["ratings"], ratings);
    assert_eq!(judgment["metadata"]["failedQueries"], 0);
    let wrong =
        json!({"judgmentRatings": [{"query": "hat", "ratings": [{"docId": "1", "rating": 7}]}]});
    let (status, answer) = shop.app.call(&path, Some(wrong)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let why = "Validation Failed: 1: rating '7' for docId 1 must be a number between 0 and 1;";
    assert_eq!(answer["error"]["reason"], why);
}

#[rstest]
#[case::correct("PUT", "", "Rating update is only supported for LLM_JUDGMENT type")]
#[case::retry("POST", "/_retry", "Retry is only supported for LLM_JUDGMENT type")]
#[tokio::test]
async fn ratings_of_people_are_not_of_a_model(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] end: &str,
    #[case] why: &str,
) {
    let ratings = json!([{"query": "hat", "ratings": [{"docId": "1", "rating": 1}]}]);
    let judgment = json!({"name": "j", "type": "IMPORT_JUDGMENT", "judgmentRatings": ratings});
    let id = app.put("judgments", judgment.clone()).await;
    let request = format!("{method} {API}/judgments/{id}{end}");
    let (status, answer) = app.call(&request, Some(judgment)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], why);
}
