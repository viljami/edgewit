//! The texts are those OpenSearch 3.10.1 answers; `edgewit-security` checks the others.

use axum::http::Method;
use rstest::rstest;
use serde_json::{Value, json};

use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, file, fixture, fixture_with},
};

const API: &str = "/_plugins/_security/api/nodesdn";

/// A server whose `writer` may say which nodes join. `nodes_dn.yml` has the entry `seed`.
fn changeable() -> Fixture {
    let roles = "
logs_reader:
  cluster_permissions: ['*']
logs_writer:
  cluster_permissions: ['restapi:admin/nodesdn']
";
    let files = [
        ("roles.yml", file("roles", roles)),
        (
            "nodes_dn.yml",
            file("nodesdn", "seed:\n  nodes_dn: ['CN=s']\n"),
        ),
    ];
    fixture_with(&files, |_| None)
}

async fn ask(
    fixture: &Fixture,
    user: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let (name, value) = as_login(user, PASSWORD);
    let request = fixture.server.method(method, path).add_header(name, value);
    let answer = match body {
        Some(body) => request.json(&body).await,
        None => request.await,
    };
    (answer.status_code().as_u16(), answer.json())
}

#[tokio::test]
async fn the_entries_are_shown_and_changed() {
    let fixture = changeable();
    let get = |path: String| {
        let fixture = &fixture;
        async move { ask(fixture, "writer", Method::GET, &path, None).await }
    };
    let seed = json!({"nodes_dn": ["CN=s"]});
    assert_eq!(get(API.to_owned()).await, (200, json!({"seed": seed})));
    let (path, body) = (format!("{API}/a"), json!({"nodes_dn": ["CN=a"]}));
    let created = ask(&fixture, "writer", Method::PUT, &path, Some(body.clone())).await;
    let expected = json!({"status": "CREATED", "message": "'a' created."});
    assert_eq!(created, (201, expected));
    let own = json!({"nodes_dn": ["CN=node"]});
    let all = json!({"a": body, "seed": seed, "STATIC_OPENSEARCH_YML_NODES_DN": own});
    assert_eq!(get(format!("{API}?show_all")).await, (200, all));
    assert_eq!(get(path.clone()).await, (200, json!({"a": body})));
    // A restart finds them.
    let stored = fixture.dirs.1.path().join("_security/nodes_dn.json");
    let stored = edgewit_core::atomic_file::read(&stored).unwrap();
    let stored: Value = serde_json::from_slice(&stored).unwrap();
    assert_eq!(stored, json!({"a": body, "seed": seed}));

    let add = json!([{"op": "add", "path": "/nodes_dn/-", "value": "CN=b"}]);
    let patched = ask(&fixture, "writer", Method::PATCH, &path, Some(add)).await;
    let expected = json!({"status": "OK", "message": "'a' updated."});
    assert_eq!(patched, (200, expected));
    let remove = json!([{"op": "remove", "path": "/seed"}]);
    let patched = ask(&fixture, "writer", Method::PATCH, API, Some(remove)).await;
    let expected = json!({"status": "OK", "message": "Resource updated."});
    assert_eq!(patched, (200, expected));
    let left = json!({"a": {"nodes_dn": ["CN=a", "CN=b"]}});
    assert_eq!(get(API.to_owned()).await, (200, left));
    let deleted = ask(&fixture, "writer", Method::DELETE, &path, None).await;
    let expected = json!({"status": "OK", "message": "'a' deleted."});
    assert_eq!(deleted, (200, expected));
    assert_eq!(get(API.to_owned()).await, (200, json!({})));
}

#[rstest]
#[case(
    "?show_all=zz",
    "Failed to parse value [zz] as only [true] or [false] are allowed."
)]
#[case(
    "?q=1",
    "request [/_plugins/_security/api/nodesdn] contains unrecognized parameter: [q]"
)]
#[tokio::test]
async fn a_wrong_parameter_is_refused(#[case] query: &str, #[case] expected: &str) {
    let path = format!("{API}{query}");
    let (status, body) = ask(&changeable(), "writer", Method::GET, &path, None).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["reason"], expected);
}

#[rstest]
#[case(Method::PUT, "", "[GET, PATCH]")]
#[case(Method::POST, "/a", "[DELETE, GET, PATCH, PUT]")]
#[tokio::test]
async fn another_method_is_refused(
    #[case] method: Method,
    #[case] name: &str,
    #[case] allowed: &str,
) {
    let path = format!("{API}{name}");
    let (status, body) = ask(&changeable(), "writer", method.clone(), &path, None).await;
    let why =
        format!("Incorrect HTTP method for uri [{path}] and method [{method}], allowed: {allowed}");
    assert_eq!((status, &body["error"]["reason"]), (405, &json!(why)));
}

#[tokio::test]
async fn it_needs_its_own_permission_and_the_setting() {
    let (status, body) = ask(&changeable(), "admin", Method::GET, API, None).await;
    let expected = json!({"status": "FORBIDDEN", "message": "Access denied"});
    assert_eq!((status, body), (403, expected));
    let (status, body) = ask(&fixture(), "admin", Method::GET, API, None).await;
    let expected = format!("no handler found for uri [{API}] and method [GET]");
    assert_eq!((status, &body["error"]["reason"]), (400, &json!(expected)));
}
