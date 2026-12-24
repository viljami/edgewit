//! Term vectors (ADR 0227): the words of a document need the permission on its index, whichever way it is named, and
//! nobody whose role hides documents or fields gets them.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD, as_login,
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

#[tokio::test]
async fn a_role_that_hides_something_gets_no_words() {
    let (fixture, (name, value)) = people().await;
    let server = &fixture.server;
    let ask = async |path: &str| {
        let request = server.get(path).add_header(name.clone(), value.clone());
        request.await
    };

    let one = ask("/people/_termvectors/1?fields=*").await;
    let several = ask("/people/_mtermvectors?ids=1,2&fields=*").await;

    assert_eq!(one.status_code(), StatusCode::FORBIDDEN);
    let several: Value = several.json();
    for document in several["docs"].as_array().unwrap() {
        assert_eq!(document["error"]["type"], "security_exception", "{several}");
        assert_eq!(document["term_vectors"], Value::Null, "{several}");
    }
}
