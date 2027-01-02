//! Term vectors (ADR 0227): the words of a document need the permission on its index, whichever way it is named, and
//! a role that hides documents or fields hides their words and explanations (ADR 0521).

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD, as_login, reason,
    restricted::{admin, people},
};

/// The user's role allows term vectors on `people`, and on the cluster `cluster`.
#[rstest]
#[case::by_path("/people/_termvectors/1?fields=name", json!({}), "none", None)]
#[case::by_body("/people/_termvectors", json!({"_id": "1"}), "none", None)]
#[case::another_index("/secret/_termvectors/1", json!({}), "none", Some("indices:data/read/tv"))]
#[case::another_index_in_the_body(
    "/people/_termvectors", json!({"_index": "secret", "_id": "1"}), "none", Some("indices:data/read/tv")
)]
#[case::several("/people/_mtermvectors?ids=1", json!({}), "indices:data/read/mtv", None)]
#[case::not_several("/people/_mtermvectors?ids=1", json!({}), "none", Some("indices:data/read/mtv"))]
#[tokio::test]
async fn each_way_has_its_permission(
    #[case] path: &str,
    #[case] body: Value,
    #[case] cluster: &str,
    #[case] missing: Option<&str>,
) {
    let (fixture, _) = people().await;
    let api = "/_plugins/_security/api";
    let role = json!({
        "cluster_permissions": [cluster],
        "index_permissions": [{"index_patterns": ["people"], "allowed_actions": ["indices:data/read/tv"]}]
    });
    let server = &fixture.server;
    admin(server, "PUT", &format!("{api}/roles/words"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["words"]});
    admin(server, "PUT", &format!("{api}/internalusers/spock"), &user).await;

    let (name, value) = as_login("spock", NEW_PASSWORD);
    let answer = server.post(path).add_header(name, value).json(&body).await;

    match missing {
        None => assert_eq!(answer.status_code(), StatusCode::OK, "{}", answer.text()),
        Some(action) => {
            assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
            let reason = format!("no permissions for [{action}]");
            assert!(answer.text().contains(&reason), "{}", answer.text());
        }
    }
}

/// User `kirk` sees neither document "2" nor the field `ssn`.
#[rstest]
#[case::own("/people/_termvectors/1?fields=*", json!({}), "/term_vectors/note/terms/kirk/term_freq", json!(1))]
#[case::no_hidden_field("/people/_termvectors/1?fields=*", json!({}), "/term_vectors/ssn", Value::Null)]
#[case::no_hidden_document("/people/_termvectors/2?fields=*", json!({}), "", json!({"_index": "people", "_id": "2", "_version": 0, "found": false}))]
#[case::several("/people/_mtermvectors?ids=1,2&fields=*", json!({}), "/docs/1/found", json!(false))]
#[case::several_own("/people/_mtermvectors?ids=1,2&fields=*", json!({}), "/docs/0/term_vectors/owner/terms/kirk/term_freq", json!(1))]
#[case::only_asked("/people/_termvectors", json!({"doc": {"note": "spock"}}), "/term_vectors/note/terms/spock/term_freq", json!(1))]
#[case::explained("/people/_explain/1", json!({"query": {"term": {"note": "kirk"}}}), "/matched", json!(true))]
#[case::no_hidden_value("/people/_explain/1", json!({"query": {"term": {"ssn": "111"}}}), "/matched", json!(false))]
#[case::not_the_role("/people/_explain/1", json!({"query": {"match_all": {}}}), "/explanation/details", json!([]))]
#[case::source("/people/_explain/1?_source=true", json!({"query": {"match_all": {}}}), "/get/_source", json!({"owner": "kirk", "note": "note of kirk"}))]
#[case::hidden("/people/_explain/2", json!({"query": {"match_all": {}}}), "", json!({"_index": "people", "_id": "2", "matched": false}))]
#[tokio::test]
async fn what_a_role_hides_has_no_words_and_no_explanation(
    #[case] path: &str,
    #[case] body: Value,
    #[case] at: &str,
    #[case] expected: Value,
) {
    let (fixture, (name, value)) = people().await;

    let request = fixture.server.post(path).add_header(name, value);
    let mut answer: Value = request.json(&body).await.json();

    if let Some(answer) = answer.as_object_mut() {
        answer.remove("took");
    }
    let found = answer.pointer(at).cloned().unwrap_or_default();
    assert_eq!(found, expected, "{answer}");
}

/// A word with a count of 1 that no visible document has is in a hidden one.
#[tokio::test]
async fn nobody_counts_the_words_of_hidden_documents() {
    let (fixture, (name, value)) = people().await;
    let path = "/people/_termvectors/1?term_statistics=true";

    let answer = fixture.server.get(path).add_header(name, value).await;

    answer.assert_status(StatusCode::FORBIDDEN);
    let expected = "[term_statistics] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [people]";
    assert_eq!(reason(&answer), expected);
}
