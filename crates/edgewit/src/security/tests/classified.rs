//! Every documented endpoint has the permission it needs: one without falls to a permission that `cluster:*` covers,
//! so a user without any permission on an index would reach them all with it.

use axum::http::{Method, StatusCode};
use edgewit_security::action::{Access, UNCLASSIFIED, classify};
use regex::Regex;
use serde_json::json;

use super::{NEW_PASSWORD, as_login, fixture, restricted::admin};

/// Every documented endpoint with `index` as its index expression.
fn endpoints(index: &str) -> Vec<(Method, String)> {
    let document = crate::documented_routes().into_openapi();
    let other = Regex::new(r"\{[^}]+\}").expect("regex");
    let mut endpoints = Vec::new();
    for (path, item) in &document.paths.paths {
        let path = path
            .replace("{index}", index)
            .replace("{things}", "judgments");
        let path = other.replace_all(&path, "x").into_owned();
        for (method, documented) in [
            (Method::GET, &item.get),
            (Method::HEAD, &item.head),
            (Method::POST, &item.post),
            (Method::PUT, &item.put),
            (Method::DELETE, &item.delete),
        ] {
            if documented.is_some() {
                endpoints.push((method, path.clone()));
            }
        }
    }
    endpoints
}

#[test]
fn every_documented_endpoint_has_its_permission() {
    for index in ["logs", "_all", "*"] {
        let unclassified: Vec<_> = endpoints(index)
            .into_iter()
            .filter(|(method, path)| match classify(method.as_str(), path) {
                Access::Check(required) => required.cluster.contains(&UNCLASSIFIED),
                Access::SecurityApi(_) => false,
            })
            .collect();
        assert!(unclassified.is_empty(), "{index}: {unclassified:#?}");
    }
}

#[tokio::test]
async fn permissions_on_the_cluster_reach_no_index() {
    let fixture = fixture();
    let server = &fixture.server;
    admin(server, "PUT", "/logs", &json!({})).await;
    let api = "/_plugins/_security/api";
    let role = json!({"cluster_permissions": ["cluster_all"], "index_permissions": []});
    admin(server, "PUT", &format!("{api}/roles/operator"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["operator"]});
    admin(server, "PUT", &format!("{api}/internalusers/uhura"), &user).await;

    for (method, path) in [
        (Method::GET, "/_all/_search"),
        (Method::GET, "/%5Fall/_search"),
        (Method::GET, "/_all"),
        (Method::GET, "/_settings"),
        (Method::PUT, "/_settings"),
        (Method::DELETE, "/_all"),
    ] {
        let (name, value) = as_login("uhura", NEW_PASSWORD);
        let sent = server.method(method.clone(), path).json(&json!({}));
        let refused = sent.add_header(name, value).await;
        assert_eq!(
            refused.status_code(),
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
}
