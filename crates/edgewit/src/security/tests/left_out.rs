//! `do_not_fail_on_forbidden` (ADR 0362): requests go on without the indices their user may not read. The answers for
//! `a*` are those OpenSearch 3.10.1 gives the same role.

use axum::http::{Method, StatusCode};
use axum_test::{TestResponse, TestServer};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Fixture, NEW_PASSWORD, as_login,
    fixture::{file, fixture_with},
    restricted::admin,
};

/// Indices `a1`, `a2` and `b1` with two documents each, and `closed-a`, of which `uhura` may read `a*`, on a server
/// that says `config` in `config.dynamic`.
async fn some(config: &str) -> Fixture {
    let domain = "{http_authenticator: {type: basic}, authentication_backend: {type: internal}}";
    let config = format!("config:\n  dynamic:\n    authc: {{basic: {domain}}}\n    {config}\n");
    let fixture = fixture_with(&[("config.yml", file("config", &config))], |_| None);
    let server = &fixture.server;
    let api = "/_plugins/_security/api";
    let role = json!({
        "cluster_permissions": [
            "cluster_composite_ops", "cluster_monitor", "cluster:admin/opendistro/asynchronous_search/submit"
        ],
        "index_permissions": [{
            "index_patterns": ["a*", "shut-a"],
            "allowed_actions": [
                "read", "indices_monitor", "indices:admin/resolve/index", "indices:admin/aliases/*",
                "indices:admin/shards/search_shards", "indices:admin/mappings/fields/get*"
            ]
        }]
    });
    admin(server, "PUT", &format!("{api}/roles/some"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["some"]});
    admin(server, "PUT", &format!("{api}/internalusers/uhura"), &user).await;
    for index in ["a1", "a2", "b1", "shut-a", "shut-b"] {
        for n in 1..=2 {
            let path = format!("/{index}/_doc/{index}-{n}?refresh=true");
            admin(server, "PUT", &path, &json!({"n": n})).await;
        }
    }
    for index in ["shut-a", "shut-b"] {
        admin(server, "POST", &format!("/{index}/_close"), &json!({})).await;
    }
    let one = json!({"term": {"n": 1}});
    let aliases = json!({"actions": [
        {"add": {"indices": ["a1", "b1"], "alias": "both"}},
        {"add": {"indices": ["a1", "b1"], "alias": "first", "filter": one}},
    ]});
    admin(server, "POST", "/_aliases", &aliases).await;
    fixture
}

async fn ask(server: &TestServer, method: &str, path: &str, body: &Value) -> TestResponse {
    let (name, value) = as_login("uhura", NEW_PASSWORD);
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let request = server.method(method, path).add_header(name, value);
    request.json(body).await
}

/// The ids that `answer` found, sorted.
fn ids(answer: &Value) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let mut ids: Vec<&str> = hits.iter().filter_map(|hit| hit["_id"].as_str()).collect();
    ids.sort_unstable();
    ids
}

const ALL_OF_A: &[&str] = &["a1-1", "a1-2", "a2-1", "a2-2"];
const A1: &[&str] = &["a1-1", "a1-2"];

#[tokio::test]
async fn a_search_goes_on_without_forbidden_indices() {
    let fixture = some("do_not_fail_on_forbidden: true").await;
    for (path, expected) in [
        ("/_search", ALL_OF_A),
        ("/*/_search", ALL_OF_A),
        ("/a*,b*/_search", ALL_OF_A),
        ("/a*,b*/_search?expand_wildcards=open", ALL_OF_A),
        ("/_search?expand_wildcards=open,hidden", ALL_OF_A),
        ("/a1,b1/_search", A1),
        ("/a1,missing/_search", A1),
        ("/*,-a2/_search", A1),
        // The indices of an alias take its place, without its filter.
        ("/both/_search", A1),
        ("/first/_search", A1),
        ("/none*/_search", &[]),
    ] {
        let answer = ask(&fixture.server, "GET", path, &json!({})).await;
        answer.assert_status_ok();
        assert_eq!(ids(&answer.json()), expected, "{path}");
    }
}

#[rstest]
#[case::one("/b1/_search")]
#[case::pattern_of_others("/b1*/_search")]
#[case::one_and_a_missing_one("/b1,missing/_search")]
#[case::a_missing_one("/missing/_search")]
#[case::ignored("/b1/_search?ignore_unavailable=true")]
#[case::document("/b1/_doc/b1-1")]
#[case::mappings("/a1,b1/_mapping")]
#[case::all_mappings("/_mapping")]
#[case::segments("/b1/_cache/clear")]
#[tokio::test]
async fn nothing_to_read_and_other_actions_are_refused(#[case] path: &str) {
    let fixture = some("do_not_fail_on_forbidden: true").await;
    let answer = ask(&fixture.server, "GET", path, &json!({})).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN, "{path}");
}

#[tokio::test]
async fn an_empty_answer_when_it_is_asked_for() {
    let both = "do_not_fail_on_forbidden: true\n    do_not_fail_on_forbidden_empty: true";
    let fixture = some(both).await;
    let server = &fixture.server;
    for path in ["/b1/_search", "/missing/_search", "/none*/_search"] {
        let answer = ask(server, "GET", path, &json!({})).await;
        answer.assert_status_ok();
        assert!(ids(&answer.json()).is_empty(), "{path}");
    }
    for path in ["/b1/_settings", "/b1/_alias", "/b1/_mapping/field/n"] {
        let answer = ask(server, "GET", path, &json!({})).await;
        assert_eq!(answer.json::<Value>(), json!({}), "{path}");
    }
    let stats = ask(server, "GET", "/b1/_stats/docs", &json!({})).await;
    assert_eq!(stats.json::<Value>()["indices"], json!({}));
    let listed = ask(server, "GET", "/_cat/indices/b1?h=index", &json!({})).await;
    assert_eq!(listed.text(), "");
    let mapping = ask(server, "GET", "/b1/_mapping", &json!({})).await;
    assert_eq!(mapping.status_code(), StatusCode::FORBIDDEN);
}

#[rstest]
#[case::unset("anonymous: false")]
#[case::off("do_not_fail_on_forbidden: false")]
#[case::empty_alone("do_not_fail_on_forbidden_empty: true")]
#[tokio::test]
async fn without_the_setting_all_of_it_is_refused(#[case] config: &str) {
    let fixture = some(config).await;
    let answer = ask(&fixture.server, "GET", "/a1,b1/_search", &json!({})).await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
}

/// The names of the indices that each request shows, by a pointer to the object or list that holds them.
#[tokio::test]
async fn requests_about_indices_show_the_permitted_ones() {
    let fixture = some("do_not_fail_on_forbidden: true").await;
    let server = &fixture.server;
    for (path, pointer) in [
        ("/_settings", ""),
        ("/_settings/index.number_of_shards", ""),
        ("/_mapping/field/n", ""),
        ("/_stats/docs", "/indices"),
        ("/_search_shards", "/indices"),
    ] {
        let answer = ask(server, "GET", path, &json!({})).await;
        answer.assert_status_ok();
        let answer: Value = answer.json();
        let shown = answer.pointer(pointer).and_then(Value::as_object);
        let names: Vec<&String> = shown.expect("an object").keys().collect();
        assert_eq!(names, ["a1", "a2"], "{path}");
    }
    let caps = ask(server, "GET", "/_field_caps?fields=n", &json!({})).await;
    assert_eq!(caps.json::<Value>()["indices"], json!(["a1", "a2"]));
    let aliases = ask(server, "GET", "/_alias", &json!({})).await;
    let aliases: Value = aliases.json();
    let names: Vec<&String> = aliases.as_object().expect("an object").keys().collect();
    assert_eq!(names, ["a1", "a2", "shut-a"]);
    let aliases = ask(server, "GET", "/_alias/both", &json!({})).await;
    let both = json!({"a1": {"aliases": {"both": {}}}});
    assert_eq!(aliases.json::<Value>(), both);
    let head = ask(server, "HEAD", "/b1,a1/_alias/both", &json!({})).await;
    head.assert_status_ok();
    let resolved = ask(server, "GET", "/_resolve/index/*", &json!({})).await;
    let resolved: Value = resolved.json();
    assert_eq!(resolved["indices"][1]["name"], "a2");
    assert_eq!(resolved["indices"].as_array().map(Vec::len), Some(2));
    assert_eq!(resolved["aliases"], json!([]));

    for (path, expected) in [
        ("/_cat/indices?h=index&s=index", "a1\na2\nshut-a\n"),
        ("/_cat/indices/a1,b1?h=index", "a1\n"),
        ("/_cat/shards?h=index&s=index", "a1\na1\na2\na2\n"),
        ("/_cat/count?h=count", "4\n"),
        ("/_cat/count/a1,b1?h=count", "2\n"),
        (
            "/_cat/aliases?h=alias,index&s=alias",
            "both  a1\nfirst a1\n",
        ),
        ("/_cat/aliases/both?h=index", "a1\n"),
    ] {
        let answer = ask(server, "GET", path, &json!({})).await;
        assert_eq!(answer.text(), expected, "{path}");
    }
}

#[tokio::test]
async fn each_search_of_a_msearch_is_reduced_on_its_own() {
    let fixture = some("do_not_fail_on_forbidden: true").await;
    let headers = [
        json!({"index": "a1"}),
        json!({"index": "b1"}),
        json!({"index": ["a1", "b1"], "preference": "_local"}),
        json!({}),
        json!({"indices": "none*"}),
    ];
    let query = json!({"query": {"match_all": {}}});
    let lines = headers
        .iter()
        .flat_map(|header| [header.to_string(), query.to_string()]);
    let body = lines.collect::<Vec<_>>().join("\n") + "\n";
    let (name, value) = as_login("uhura", NEW_PASSWORD);
    let request = fixture.server.post("/_msearch").add_header(name, value);
    let answer: Value = request
        .text(body)
        .content_type("application/json")
        .await
        .json();
    let answers = answer["responses"].as_array().expect("responses");
    let found = |at: usize| ids(&answers[at]);
    assert_eq!(answers.len(), 5, "{answer}");
    assert_eq!(found(0), A1);
    assert_eq!(answers[1]["status"], 403);
    assert_eq!(found(2), A1);
    assert_eq!(found(3), ALL_OF_A);
    assert!(found(4).is_empty());
}

/// A point in time is opened on the permitted indices, and searched without naming any.
#[tokio::test]
async fn a_point_in_time_holds_the_permitted_indices() {
    let fixture = some("do_not_fail_on_forbidden: true").await;
    let server = &fixture.server;
    let path = "/a1,b1/_search/point_in_time?keep_alive=1m";
    let opened: Value = ask(server, "POST", path, &json!({})).await.json();
    let body = json!({"pit": {"id": opened["pit_id"]}});
    let answer = ask(server, "GET", "/_search", &body).await;
    assert_eq!(ids(&answer.json()), A1);

    let path = "/_plugins/_asynchronous_search?wait_for_completion_timeout=10s";
    let answer: Value = ask(server, "POST", path, &json!({})).await.json();
    assert_eq!(ids(&answer["response"]), ALL_OF_A);
}

/// OpenSearch Dashboards reads there whether an index pattern may match forbidden indices.
#[rstest]
#[case::refused("do_not_fail_on_forbidden: false", false)]
#[case::left_out("do_not_fail_on_forbidden: true", true)]
#[tokio::test]
async fn dashboards_learns_of_the_setting(#[case] config: &str, #[case] on: bool) {
    let fixture = some(config).await;
    let path = "/_plugins/_security/dashboardsinfo";
    let answer: Value = ask(&fixture.server, "GET", path, &json!({})).await.json();
    assert_eq!(answer["not_fail_on_forbidden_enabled"], on);
}
