//! Experiments that compare searches or measure them.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::{API, PATIENCE, asked, configuration, done, put, query_set, shop, shown};
use crate::call::ok;

const PLAIN: &str = r#"{"query": {"match": {"name": "%queryText%"}}}"#;
const CHEAP: &str =
    r#"{"size": 2, "sort": [{"price": "asc"}], "query": {"match": {"name": "{{queryText}}"}}}"#;
const HYBRID: &str = r#"{"query": {"hybrid": {"queries": [{"match": {"name": "%SearchText%"}}, {"range": {"price": {"gte": 6}}}]}}}"#;

/// What the experiments use.
struct Used {
    set: String,
    plain: String,
    cheap: String,
    judgment: String,
}

impl Used {
    async fn new() -> Self {
        let index = shop().await;
        let judgment = json!({"name": "by hand", "type": "IMPORT_JUDGMENT", "judgmentRatings": [
            {"query": "red shoe", "ratings": [
                {"docId": "1", "rating": "1.0"}, {"docId": "3", "rating": 0.5}, {"docId": "4", "rating": 0.1}
            ]},
            {"query": "hat", "ratings": [{"docId": "4", "rating": 3}]},
        ]});
        let judgment = put("PUT", "/judgments", &judgment, "judgment_id").await;
        done(&format!("/judgments/{judgment}")).await;
        Self {
            set: query_set(&["red shoe", "hat", "zzz"]).await,
            plain: configuration(&index, PLAIN).await,
            cheap: configuration(&index, CHEAP).await,
            judgment,
        }
    }

    fn names(&self) -> [(&String, &'static str); 4] {
        [
            (&self.set, "the query set"),
            (&self.plain, "the plain search"),
            (&self.cheap, "the cheap search"),
            (&self.judgment, "the judgment"),
        ]
    }

    /// Runs an experiment to its end: its id and its document.
    async fn run(&self, kind: &str, configurations: &[&String]) -> (String, Value) {
        let judgments: Vec<&String> = match kind {
            "PAIRWISE_COMPARISON" => Vec::new(),
            _ => vec![&self.judgment],
        };
        let experiment = json!({
            "type": kind, "querySetId": self.set, "searchConfigurationList": configurations,
            "judgmentList": judgments, "size": 3,
        });
        let id = put("PUT", "/experiments", &experiment, "experiment_id").await;
        let mut document = done(&format!("/experiments/{id}")).await;
        assert_eq!(document["name"], format!("{kind}-{}", &id[..8]));
        assert!(document["inputSignature"].take().is_object());
        sort(&mut document["results"]);
        (id, document)
    }
}

/// OpenSearch does the queries at the same time, so their results come in any order.
fn sort(results: &mut Value) {
    let text = |result: &Value| {
        let names = ["queryText", "query_text", "searchText"];
        let mut texts = names.iter().filter_map(|name| result[*name].as_str());
        texts.next().map(str::to_owned)
    };
    if let Some(results) = results.as_array_mut() {
        results.sort_by_key(text);
    }
}

/// What the experiment `id` left in `index`, once there are `count`.
async fn left(index: &str, id: &str, count: usize) -> Vec<Value> {
    let search = json!({"size": 1000, "query": {"term": {"experimentId": id}}}).to_string();
    let end = std::time::Instant::now() + PATIENCE;
    loop {
        ok("POST", &format!("/{index}/_refresh"), None).await;
        let found = ok("POST", &format!("/{index}/_search"), Some(&search)).await;
        let hits = found["hits"]["hits"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if hits.len() == count {
            return hits
                .into_iter()
                .map(|mut hit| hit["_source"].take())
                .collect();
        }
        assert!(
            std::time::Instant::now() < end,
            "{index} has {} documents",
            hits.len()
        );
        sleep(std::time::Duration::from_millis(100)).await;
    }
}

const RESULTS: &str = "search-relevance-evaluation-result";
const VARIANTS: &str = "search-relevance-experiment-variant";

#[tokio::test]
async fn two_searches_are_compared() {
    let used = Used::new().await;
    let (_, experiment) = used
        .run("PAIRWISE_COMPARISON", &[&used.plain, &used.cheap])
        .await;
    // OpenSearch does the searches at the same time, too.
    let mut experiment = shown(&experiment, &used.names());
    for result in experiment["results"].as_array_mut().expect("results") {
        let snapshots = result["snapshots"].as_array_mut().expect("snapshots");
        snapshots.sort_by_key(|snapshot| snapshot["searchConfigurationId"].to_string());
    }
    assert_json_snapshot!("two_searches_are_compared", experiment);
}

#[tokio::test]
async fn a_search_is_measured_by_judgments() {
    let used = Used::new().await;
    let (id, experiment) = used.run("POINTWISE_EVALUATION", &[&used.plain]).await;
    let mut results = Value::Array(left(RESULTS, &id, 2).await);
    sort(&mut results);
    let mut variants = left(VARIANTS, &id, 3).await;
    variants.sort_by_key(|variant| variant["results"]["details"].to_string());
    let mut names = used.names().to_vec();
    names.push((&id, "the experiment"));
    let all = json!({"experiment": experiment, "results": results, "variants": variants});
    assert_json_snapshot!("a_search_is_measured_by_judgments", shown(&all, &names));
}

#[tokio::test]
async fn ways_to_combine_two_queries_are_tried() {
    let used = Used::new().await;
    let hybrid = configuration(&shop().await, HYBRID).await;
    let (id, experiment) = used.run("HYBRID_OPTIMIZER", &[&hybrid]).await;
    let of_words = &experiment["results"][0];
    assert_eq!(
        of_words["evaluationResults"].as_array().map(Vec::len),
        Some(82)
    );
    let results = left(RESULTS, &id, 3 * 82).await;
    let measured = |query: &str, how: &str| {
        let mut results = results.iter();
        let found = results.find(|result| {
            result["searchText"] == query && result["experimentVariantParameters"] == how
        });
        found.map(|found| (&found["documentIds"], &found["metrics"]))
    };
    let tried = [
        "combination=rrf, rank_constant=60",
        "combination=arithmetic_mean, normalization=min_max, weights=0.3;0.7",
        "combination=harmonic_mean, normalization=l2, weights=1.0;0.0",
        "combination=arithmetic_mean, normalization=z_score, weights=0.5;0.5",
    ];
    let tried = tried.map(|how| (how, measured("red shoe", how), measured("hat", how)));
    assert_json_snapshot!("ways_to_combine_two_queries_are_tried", tried);
}

#[tokio::test]
async fn a_search_that_cannot_be_read_is_an_error_of_the_variant() {
    let used = Used::new().await;
    let broken = configuration(&shop().await, "zz").await;
    let (id, experiment) = used.run("POINTWISE_EVALUATION", &[&broken]).await;
    assert_eq!(experiment["status"], "COMPLETED");
    assert_eq!(experiment["results"][0]["evaluationId"], Value::Null);
    let variants = left(VARIANTS, &id, 3).await;
    for variant in variants {
        assert_eq!(
            (&variant["status"], &variant["results"]["error"]),
            (&json!("ERROR"), &json!("Failed to build search request"))
        );
    }
}

#[tokio::test]
async fn an_experiment_says_whether_what_it_used_has_changed() {
    let used = Used::new().await;
    let (id, _) = used.run("POINTWISE_EVALUATION", &[&used.plain]).await;
    let path = format!("/experiments/{id}/validate");
    let (_, before) = asked("GET", &path, None).await;
    let set = format!(
        "/search-relevance-queryset/_update/{}?refresh=true",
        used.set
    );
    let other = json!({"doc": {"querySetQueries": [{"queryText": "other", "customFields": {}}]}});
    ok("POST", &set, Some(&other.to_string())).await;
    let (_, after) = asked("GET", &path, None).await;
    assert_eq!(before["status"], "VALID");
    assert_eq!(after["status"], "DRIFTED");
    assert_json_snapshot!(
        "an_experiment_says_whether_what_it_used_has_changed",
        [before, after]
    );
}

#[tokio::test]
async fn a_new_name_and_description() {
    let used = Used::new().await;
    let (id, _) = used
        .run("PAIRWISE_COMPARISON", &[&used.plain, &used.cheap])
        .await;
    let path = format!("/experiments/{id}");
    let changed = json!({"name": " new ", "description": "x"});
    let changed = asked("PATCH", &path, Some(&changed)).await;
    assert_eq!(
        changed,
        (
            StatusCode::OK,
            json!({"experiment_id": id, "experiment_result": "updated"})
        )
    );
    let experiment = done(&path).await;
    assert_eq!(
        (&experiment["name"], &experiment["description"]),
        (&json!("new"), &json!("x"))
    );
}

#[rstest]
#[case::the_query_set("query set", "query_sets")]
#[case::the_search_configuration("search configuration", "search_configurations")]
#[case::the_judgment("judgement", "judgments")]
#[tokio::test]
async fn what_an_experiment_uses_stays_as_long_as_it(#[case] what: &str, #[case] path: &str) {
    let used = Used::new().await;
    let (experiment, _) = used.run("POINTWISE_EVALUATION", &[&used.plain]).await;
    let id = match path {
        "query_sets" => &used.set,
        "judgments" => &used.judgment,
        _ => &used.plain,
    };
    let (status, refused) = asked("DELETE", &format!("/{path}/{id}"), None).await;
    let reason = format!(
        "{what} cannot be deleted as it is currently used by experiments with ids {experiment}"
    );
    assert_eq!(
        (status, &refused["error"]["reason"]),
        (StatusCode::CONFLICT, &json!(reason))
    );

    left(RESULTS, &experiment, 2).await;
    left(VARIANTS, &experiment, 3).await;
    ok("DELETE", &format!("{API}/experiments/{experiment}"), None).await;
    left(RESULTS, &experiment, 0).await;
    left(VARIANTS, &experiment, 0).await;
    ok("DELETE", &format!("{API}/{path}/{id}"), None).await;
}
