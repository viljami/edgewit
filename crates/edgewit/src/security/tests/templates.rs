//! Search templates (ADR 0220): the search that one makes shows what the caller may see, and each endpoint has its own
//! permission.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD, as_login,
    restricted::{admin, people},
};

#[tokio::test]
async fn a_template_shows_only_own_documents_without_hidden_fields() {
    let (fixture, (name, value)) = people().await;
    let by_ssn = json!({"source": {"aggs": {"n": {"terms": {"field": "{{field}}"}}}}, "params": {"field": "ssn"}});
    let path = "/people/_search/template";
    let request = fixture.server.post(path).add_header(name, value);
    let answer: Value = request.json(&by_ssn).await.json();
    assert_eq!(answer["hits"]["total"]["value"], 2, "{answer}");
    assert_eq!(answer["aggregations"]["n"]["buckets"], json!([]));
    assert!(!answer.to_string().contains("111"), "{answer}");
}

#[tokio::test]
async fn several_templates_show_only_own_documents() {
    let (fixture, (name, value)) = people().await;
    let body =
        "{\"index\": \"people\"}\n{\"source\": {}}\n{\"index\": \"secret\"}\n{\"source\": {}}\n";
    let request = fixture.server.post("/_msearch/template");
    let answer: Value = request.add_header(name, value).text(body).await.json();
    assert_eq!(
        answer["responses"][0]["hits"]["total"]["value"], 2,
        "{answer}"
    );
    assert_eq!(
        answer["responses"][1]["error"]["type"],
        "security_exception"
    );
}

/// The user's role allows searches, by a template or not, on `people`, and on the cluster `cluster`.
#[rstest]
#[case::search("/people/_search/template", "none", None)]
#[case::other_index(
    "/secret/_search/template",
    "none",
    Some("indices:data/read/search/template")
)]
#[case::render("/_render/template", "indices:data/read/search/template/render", None)]
#[case::no_render(
    "/_render/template",
    "none",
    Some("indices:data/read/search/template/render")
)]
#[case::several("/people/_msearch/template", "indices:data/read/msearch*", None)]
#[case::not_several(
    "/people/_msearch/template",
    "none",
    Some("indices:data/read/msearch/template")
)]
#[case::script("/_scripts/s", "cluster:admin/script/put", None)]
#[case::no_script(
    "/_scripts/s",
    "cluster:admin/script/get",
    Some("cluster:admin/script/put")
)]
#[tokio::test]
async fn each_endpoint_has_its_permission(
    #[case] path: &str,
    #[case] cluster: &str,
    #[case] missing: Option<&str>,
) {
    let (fixture, _) = people().await;
    let api = "/_plugins/_security/api";
    let role = json!({
        "cluster_permissions": [cluster],
        "index_permissions": [{
            "index_patterns": ["people"], "allowed_actions": ["indices:data/read/search*"]
        }]
    });
    let server = &fixture.server;
    admin(server, "PUT", &format!("{api}/roles/searches"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["searches"]});
    admin(server, "PUT", &format!("{api}/internalusers/spock"), &user).await;

    let body = if path.contains("_msearch") {
        "{}\n{\"source\": {}}\n"
    } else if path.contains("_scripts") {
        "{\"script\": {\"lang\": \"mustache\", \"source\": \"\"}}"
    } else {
        "{\"source\": {}}"
    };
    let (name, value) = as_login("spock", NEW_PASSWORD);
    let request = server.post(path).add_header(name, value);
    let answer = request.text(body).content_type("application/json").await;

    match missing {
        None => assert_eq!(answer.status_code(), StatusCode::OK, "{}", answer.text()),
        Some(action) => {
            assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
            let reason = format!("no permissions for [{action}]");
            assert!(answer.text().contains(&reason), "{}", answer.text());
        }
    }
}
