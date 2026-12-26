//! Every documented read endpoint, asked by a user whose role allows every action on `people` but shows only his own
//! document without `ssn`: whatever an endpoint answers, nothing hidden is in it. The endpoints come from the API's
//! own description, so a new one is asked too.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use regex::Regex;
use serde_json::{Value, json};
use utoipa::openapi::RefOr;

use super::{Fixture, NEW_PASSWORD, as_login, fixture, restricted::admin};

/// What only the hidden field and the other user's document hold, each one word so that a list of terms shows it too.
const HIDDEN: [&str; 4] = ["ssnone", "ssntwo", "spock", "spocknote"];

/// What the user may see of his document.
const SHOWN: &str = "kirknote";

async fn people() -> Fixture {
    let fixture = fixture();
    let server = &fixture.server;
    let mappings = json!({"mappings": {"properties": {
        "owner": {"type": "keyword"}, "ssn": {"type": "keyword"}, "note": {"type": "text"}
    }}});
    admin(server, "PUT", "/people", &mappings).await;
    let api = "/_plugins/_security/api";
    let role = json!({
        "cluster_permissions": ["*"],
        "index_permissions": [{
            "index_patterns": ["people"],
            "dls": r#"{"term": {"owner": "kirk"}}"#,
            "fls": ["~ssn"],
            "allowed_actions": ["*"]
        }]
    });
    admin(server, "PUT", &format!("{api}/roles/own"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["own"]});
    admin(server, "PUT", &format!("{api}/internalusers/kirk"), &user).await;
    fixture
}

/// Puts both documents (back) into the open index: some of the endpoints asked write or close it.
async fn restore(server: &TestServer) {
    admin(server, "POST", "/people/_open", &json!({})).await;
    for (id, owner, ssn, note) in [
        ("1", "kirk", "ssnone", "kirknote"),
        ("2", "spock", "ssntwo", "spocknote"),
    ] {
        let doc = json!({"owner": owner, "ssn": ssn, "note": note});
        admin(
            server,
            "PUT",
            &format!("/people/_doc/{id}?refresh=true"),
            &doc,
        )
        .await;
    }
}

/// The bodies that make an endpoint show documents, terms or fields.
fn bodies() -> Vec<String> {
    let everything = json!({"match_all": {}});
    let mut bodies: Vec<String> = [
        json!({
            "query": everything,
            "aggs": {
                "owners": {"terms": {"field": "owner"}}, "ssns": {"terms": {"field": "ssn"}},
                "rare": {"rare_terms": {"field": "owner", "max_doc_count": 100}}, "rare_ssns": {"rare_terms": {"field": "ssn"}},
                "shared": {"adjacency_matrix": {"filters": {"every": {"match_all": {}}}}, "aggs": {"hits": {"top_hits": {}}}},
                "best": {"sampler": {}, "aggs": {"owners": {"significant_terms": {"field": "owner", "min_doc_count": 0, "script_heuristic": {"script": "1"}}}}},
                "words": {"significant_text": {"field": "note", "source_fields": ["note", "ssn", "owner"], "min_doc_count": 0, "script_heuristic": {"script": "1"}}},
                "hits": {"top_hits": {}},
                "every": {"global": {}, "aggs": {"hits": {"top_hits": {}}, "owners": {"terms": {"field": "owner"}}}},
                "unmatched": {"terms": {"field": "owner", "min_doc_count": 0, "order": {"_count": "asc"}}}
            },
            "docvalue_fields": ["ssn", "owner"], "fields": ["*"], "explain": true
        }),
        json!({"query": everything, "sort": [{"owner": "desc"}]}),
        json!({"query": everything}),
        json!({"docs": [{"_index": "people", "_id": "1"}, {"_index": "people", "_id": "2"}]}),
        json!({"ids": ["1", "2"]}),
        json!({"source": {"query": everything, "fields": ["{{f}}"], "aggs": {"ssns": {"terms": {"field": "ssn"}}}}, "params": {"f": "*"}}),
        json!({"requests": [{"id": "every", "request": {"query": everything, "fields": ["*"]}, "ratings": [], "summary_fields": ["*"]}], "metric": {"dcg": {}}}),
        json!({"query": "SELECT * FROM people"}),
        json!({"query": "source=people"}),
    ]
    .iter()
    .map(Value::to_string)
    .collect();
    bodies.push(String::new());
    let index = json!({"index": "people"});
    bodies.push(format!(
        "{index}\n{}\n",
        json!({"source": {"query": everything}})
    ));
    bodies.push(format!("{index}\n{}\n", json!({"query": everything})));
    bodies
}

/// Every documented `GET` and `POST` endpoint with `{index}` as `people`, once for each document in place of its
/// other parameters, and once more with every field when it takes a list of them.
fn endpoints() -> Vec<(Method, String)> {
    let document = crate::documented_routes().into_openapi();
    let other = Regex::new(r"\{[^}]+\}").expect("regex");
    let mut endpoints = Vec::new();
    for (path, item) in &document.paths.paths {
        let of_people = path.replace("{index}", "people");
        let paths: BTreeSet<String> = ["1", "2"]
            .iter()
            .map(|id| other.replace_all(&of_people, *id).into_owned())
            .collect();
        for (method, documented) in [(Method::GET, &item.get), (Method::POST, &item.post)] {
            let Some(operation) = documented else {
                continue;
            };
            let fields = operation.parameters.iter().flatten().any(
                |parameter| matches!(parameter, RefOr::T(parameter) if parameter.name == "fields"),
            );
            for path in &paths {
                endpoints.push((method.clone(), path.clone()));
                if fields {
                    endpoints.push((method.clone(), format!("{path}?fields=*")));
                }
            }
        }
    }
    endpoints
}

async fn ask(server: &TestServer, method: &Method, path: &str, body: &str) -> (StatusCode, String) {
    let (name, value) = as_login("kirk", NEW_PASSWORD);
    let request = server.method(method.clone(), path).add_header(name, value);
    let response = if body.is_empty() {
        request.await
    } else {
        request.text(body).content_type("application/json").await
    };
    (response.status_code(), response.text())
}

#[tokio::test]
async fn no_read_endpoint_shows_a_hidden_document_or_field() {
    let fixture = people().await;
    let mut shown = BTreeSet::new();
    let mut leaks = Vec::new();

    restore(&fixture.server).await;
    for (method, path) in endpoints() {
        for body in bodies() {
            let (status, text) = ask(&fixture.server, &method, &path, &body).await;
            if status == StatusCode::OK && text.contains(SHOWN) {
                shown.insert(path.clone());
            }
            for hidden in HIDDEN.iter().filter(|hidden| text.contains(**hidden)) {
                leaks.push(format!("{method} {path} {body}: {hidden}"));
            }
        }
        if method != Method::GET {
            restore(&fixture.server).await;
        }
    }

    assert_eq!(leaks, [""; 0]);
    // Were the requests refused or the documents missing, nothing would be hidden either.
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    assert_eq!(
        shown,
        [
            "/_edgewit/people/_changes",
            "/_mget",
            "/_msearch",
            "/_msearch/template",
            "/_plugins/_asynchronous_search",
            "/_plugins/_ppl",
            "/_plugins/_sql",
            "/_rank_eval",
            "/_search",
            "/_search/template",
            "/people/_doc/1",
            "/people/_mget",
            "/people/_msearch",
            "/people/_msearch/template",
            "/people/_plugins/_asynchronous_search",
            "/people/_rank_eval",
            "/people/_search",
            "/people/_search/template",
            "/people/_source/1",
        ]
    );
}
