use rstest::rstest;
use serde_json::{Value, json};

use super::{Gone, Signature, gone};

const PLAIN: &str = r#"{"query":{"match":{"name":"%queryText%"}}}"#;
fn set() -> Value {
    json!({"querySetQueries": [{"queryText": "red shoe"}, {"queryText": "hat"}, {"queryText": "zzz"}]})
}

fn judgment() -> Value {
    json!({"judgmentRatings": [
        {"query": "red shoe", "ratings": [
            {"rating": "1.0", "docId": "1"}, {"rating": "0.5", "docId": "3"}, {"rating": "0.1", "docId": "4"}
        ]},
        {"query": "hat", "ratings": [{"rating": "3", "docId": "4"}]},
    ]})
}

fn searches(queries: &[&str]) -> Vec<Value> {
    let search = |query| json!({"index": "srwshop", "query": query, "searchPipeline": ""});
    queries.iter().map(search).collect()
}

/// These are the signatures that OpenSearch stored for the same documents.
#[rstest]
#[case::no_json(&["zz"], "c918b1dd7a2e4334aab0f4a24718c34fb67cae6c49334ed308a566ec90cb6fac")]
#[case::one(&[PLAIN], "74cc2e47d57b10590b5a614dc59c3bc4cd95a640b96f0b5e31bdbeba1add6807")]
fn signatures_are_those_of_opensearch(#[case] queries: &[&str], #[case] configurations: &str) {
    let signature = Signature::of(&set(), &searches(queries), &[judgment()]);
    let shown = json!({
        "query_set": "140408bed4d4618f996e9048f177a67a404a43781f43d01ef4d33d5a35cf056a",
        "judgment_list": "968757856e4df6eae7895a2e8130bdb15ed42f633f6e33a7febffe87771f90b0",
        "search_configurations": configurations,
    });
    assert_eq!(signature.shown(), shown);
    assert_eq!(
        Signature::stored(&json!({"inputSignature": shown})),
        Some(signature)
    );
}

#[rstest]
#[case::nothing(set(), judgment(), PLAIN, "VALID", &[])]
#[case::order(
    json!({"querySetQueries": [{"queryText": "hat"}, {"queryText": "zzz"}, {"queryText": "red shoe"}]}),
    json!({"judgmentRatings": [
        {"query": "hat", "ratings": [{"docId": "4", "rating": "3"}]},
        {"query": "red shoe", "ratings": [
            {"rating": "0.1", "docId": "4"}, {"rating": "0.5", "docId": "3"}, {"rating": "1.0", "docId": "1"}
        ]},
    ]}),
    r#" {"size": 3, "from": 4, "profile": true, "query": {"match": {"name": "%queryText%"}}}"#,
    "VALID",
    &[]
)]
#[case::queries(json!({}), judgment(), PLAIN, "QuerySet has changed since execution.", &["query_set"])]
#[case::judgments(set(), json!({}), PLAIN, "Judgment data has changed since execution.", &["judgment_list"])]
#[case::configurations(
    set(), judgment(), "{}", "Search configuration data has changed since execution.", &["search_configurations"]
)]
#[case::two(
    json!({}), judgment(), "{}", "One or more experiment inputs have changed since execution.",
    &["query_set", "search_configurations"]
)]
fn what_has_changed(
    #[case] set_now: Value,
    #[case] judgment_now: Value,
    #[case] query: &str,
    #[case] says: &str,
    #[case] changed: &[&str],
) {
    let then = Signature::of(&set(), &searches(&[PLAIN]), &[judgment()]);
    let now = Signature::of(&set_now, &searches(&[query]), &[judgment_now]);
    let compared = then.compared(&now);
    assert_eq!(compared["drifted_inputs"], json!(changed));
    let is_valid = says == "VALID";
    assert_eq!(
        compared["status"],
        if is_valid { "VALID" } else { "DRIFTED" }
    );
    let message = if is_valid {
        "Experiment inputs match the stored execution fingerprint."
    } else {
        says
    };
    assert_eq!(compared["message"], message);
}

#[test]
fn an_experiment_without_a_signature_has_none() {
    assert_eq!(Signature::stored(&json!({})), None);
}

#[rstest]
#[case::queries(
    Gone::Queries,
    "query_set",
    "QuerySet has changed or is no longer available."
)]
#[case::judgment(
    Gone::Judgment,
    "judgment_list",
    "One or more judgments have changed or are no longer available."
)]
#[case::configuration(
    Gone::Configuration,
    "search_configurations",
    "One or more search configurations have changed or are no longer available."
)]
fn what_is_gone(#[case] what: Gone, #[case] input: &str, #[case] message: &str) {
    let expected = json!({"status": "DRIFTED", "drifted_inputs": [input], "message": message});
    assert_eq!(gone(what), expected);
}
