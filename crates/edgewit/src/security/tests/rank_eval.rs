//! `_rank_eval` (ADR 0262): its searches show what the caller may see, and it needs their permissions beside its own.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD, as_login,
    restricted::{admin, people},
};

fn asked() -> Value {
    json!({
        "requests": [{"id": "all", "request": {}, "ratings": [], "summary_fields": ["*"]}],
        "metric": {"precision": {}}
    })
}

#[tokio::test]
async fn searches_find_only_own_documents_without_hidden_fields() {
    let (fixture, (name, value)) = people().await;
    let request = fixture.server.post("/people/_rank_eval");
    let answer = request.add_header(name, value).json(&asked()).await;
    let answer: Value = answer.json();
    let hits = answer["details"]["all"]["hits"].as_array().expect("hits");
    assert_eq!(hits.len(), 2, "{answer}");
    assert!(hits[0]["hit"]["_source"]["owner"] == "kirk", "{answer}");
    assert!(!answer.to_string().contains("111"), "{answer}");
}

/// The user's role allows `index` on `people` and `cluster` on the cluster.
#[rstest]
#[case::both("indices:data/read/*", "indices:data/read/msearch*", None)]
#[case::no_evaluation(
    "indices:data/read/search*",
    "indices:data/read/msearch*",
    Some("indices:data/read/rank_eval")
)]
#[case::no_searches("indices:data/read/*", "none", Some("indices:data/read/msearch"))]
#[tokio::test]
async fn an_evaluation_and_its_searches_have_their_permissions(
    #[case] index: &str,
    #[case] cluster: &str,
    #[case] missing: Option<&str>,
) {
    let (fixture, _) = people().await;
    let api = "/_plugins/_security/api";
    let role = json!({
        "cluster_permissions": [cluster],
        "index_permissions": [{"index_patterns": ["people"], "allowed_actions": [index]}]
    });
    let server = &fixture.server;
    admin(server, "PUT", &format!("{api}/roles/rates"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["rates"]});
    admin(server, "PUT", &format!("{api}/internalusers/spock"), &user).await;

    let (name, value) = as_login("spock", NEW_PASSWORD);
    let request = server.post("/people/_rank_eval").add_header(name, value);
    let answer = request.json(&asked()).await;

    match missing {
        None => assert_eq!(answer.status_code(), StatusCode::OK, "{}", answer.text()),
        Some(action) => {
            assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
            let reason = format!("no permissions for [{action}]");
            assert!(answer.text().contains(&reason), "{}", answer.text());
        }
    }
}
