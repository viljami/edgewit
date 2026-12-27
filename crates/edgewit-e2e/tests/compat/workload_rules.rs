//! `/_rules/{feature_type}`: OpenSearch's default distribution has the requests, but no feature that rules are for.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/rule-based-autotagging/rule-lifecycle-api/>

use rstest::rstest;

use crate::call::refused;

#[rstest]
#[case::list("GET", "/_rules/nope", None)]
#[case::one("GET", "/_rules/nope/x", None)]
#[case::create("PUT", "/_rules/nope", Some("{}"))]
#[case::update("PUT", "/_rules/nope/x", Some("{}"))]
#[case::delete("DELETE", "/_rules/nope/x", None)]
#[tokio::test]
async fn an_unknown_feature_has_no_rules(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let reason = "Couldn't find a feature type with name: nope. Make sure you have registered it.";
    let expected = (
        404,
        "resource_not_found_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(refused(method, path, body).await, expected);
}
