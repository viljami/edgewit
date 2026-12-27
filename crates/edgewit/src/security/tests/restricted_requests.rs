//! Requests that read documents to do something else with them (ADR 0243): a point in time, `_reindex`,
//! `_delete_by_query` and `_update_by_query` see of an index what a search by the same user sees.

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::{TestResponse, TestServer};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Fixture, NEW_PASSWORD, as_login, as_user, reason,
    restricted::{admin, people},
};

/// `people` with a user whose roles let it do everything on `people`, but for `restriction`, and on `copies-*`.
async fn restricted_by(restriction: &Value) -> (Fixture, (HeaderName, HeaderValue)) {
    let (fixture, _) = people().await;
    let mut people = json!({"index_patterns": ["people"], "allowed_actions": ["indices:*"]});
    for (name, value) in restriction.as_object().expect("restriction") {
        people[name] = value.clone();
    }
    let copies = json!({"index_patterns": ["copies-*"], "allowed_actions": ["indices:*"]});
    let role = json!({
        "cluster_permissions": ["cluster_composite_ops", "indices:data/write/reindex"],
        "index_permissions": [people, copies]
    });
    let api = "/_plugins/_security/api";
    let server = &fixture.server;
    admin(server, "PUT", &format!("{api}/roles/restricted"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["restricted"]});
    admin(server, "PUT", &format!("{api}/internalusers/uhura"), &user).await;
    (fixture, as_login("uhura", NEW_PASSWORD))
}

fn own() -> Value {
    json!({"dls": r#"{"term": {"owner": "kirk"}}"#})
}

async fn post(
    server: &TestServer,
    (name, value): &(HeaderName, HeaderValue),
    path: &str,
    body: &Value,
) -> TestResponse {
    let request = server.post(path).add_header(name.clone(), value.clone());
    request.json(body).await
}

/// The sources by id of everything in `index`, as the admin sees them.
async fn stored(server: &TestServer, index: &str) -> Value {
    admin(server, "POST", &format!("/{index}/_refresh"), &json!({})).await;
    let answer = post(
        server,
        &as_user("admin"),
        &format!("/{index}/_search"),
        &json!({}),
    )
    .await;
    sources(&answer.json())
}

fn sources(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let pairs = hits.iter().map(|hit| {
        let id = hit["_id"].as_str().expect("id").to_owned();
        (id, hit["_source"].clone())
    });
    Value::Object(pairs.collect())
}

/// `owner`'s document with this `ssn`, as the admin wrote it.
fn whole(owner: &str, ssn: &str) -> Value {
    json!({"owner": owner, "ssn": ssn, "note": format!("note of {owner}")})
}

async fn pit(server: &TestServer, login: &(HeaderName, HeaderValue)) -> Value {
    let path = "/people/_search/point_in_time?keep_alive=1m";
    let opened = post(server, login, path, &json!({})).await;
    opened.assert_status_ok();
    json!({"id": opened.json::<Value>()["pit_id"]})
}

#[rstest]
#[case::documents(own(), json!({"1": whole("kirk", "111"), "3": whole("kirk", "333")}), 2)]
#[case::fields(json!({"fls": ["owner"]}), json!({"1": {"owner": "kirk"}, "2": {"owner": "spock"}, "3": {"owner": "kirk"}}), 0)]
#[tokio::test]
async fn a_point_in_time_shows_what_its_reader_may_see(
    #[case] restriction: Value,
    #[case] shown: Value,
    #[case] with_ssn: usize,
    #[values(false, true)] opened_by_admin: bool,
) {
    let (fixture, login) = restricted_by(&restriction).await;
    let server = &fixture.server;
    let opener = if opened_by_admin {
        as_user("admin")
    } else {
        login.clone()
    };
    let pit = pit(server, &opener).await;
    let every = json!({"pit": pit, "aggs": {"ssn": {"terms": {"field": "ssn"}}}});

    let own: Value = post(server, &login, "/_search", &every).await.json();
    let all: Value = post(server, &as_user("admin"), "/_search", &every)
        .await
        .json();

    assert_eq!(sources(&own), shown);
    let buckets = own["aggregations"]["ssn"]["buckets"].as_array();
    assert_eq!(buckets.map(Vec::len), Some(with_ssn));
    assert_eq!(all["hits"]["total"]["value"], 3);
}

#[rstest]
#[case::suggestions(own(), json!({"suggest": {"s": {"text": "spook", "term": {"field": "owner"}}}}), "[suggest] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [people]")]
#[case::masked_words(json!({"masked_fields": ["owner"]}), json!({"aggs": {"s": {"significant_terms": {"field": "owner"}}}}), "is not supported by Edgewit yet for a user whose roles mask fields (masked_fields) on [people]")]
#[tokio::test]
async fn a_point_in_time_refuses_what_a_search_refuses(
    #[case] restriction: Value,
    #[case] mut body: Value,
    #[case] message: &str,
) {
    let (fixture, login) = restricted_by(&restriction).await;
    body["pit"] = pit(&fixture.server, &login).await;

    let refused = post(&fixture.server, &login, "/_search", &body).await;

    refused.assert_status(StatusCode::FORBIDDEN);
    assert!(reason(&refused).ends_with(message), "{}", refused.text());
}

/// The search names no index: the point in time's are the ones to check, whoever opened it.
#[tokio::test]
async fn a_point_in_time_is_searched_only_by_a_user_who_may_search_its_indices() {
    let (fixture, login) = restricted_by(&json!({})).await;
    let server = &fixture.server;
    admin(server, "PUT", "/secrets/_doc/1?refresh=true", &json!({})).await;
    let admins = as_user("admin");
    let mut answers = Vec::new();
    for index in ["people", "secrets", "people,secrets"] {
        let path = format!("/{index}/_search/point_in_time?keep_alive=1m");
        let opened: Value = post(server, &admins, &path, &json!({})).await.json();
        let body = json!({"pit": {"id": opened["pit_id"]}});
        let answer = post(server, &login, "/_search", &body).await;
        let message = reason(&answer);
        answers.push((
            answer.status_code().as_u16(),
            message
                .starts_with("no permissions for [indices:data/read/search] and User [name=uhura"),
        ));
    }
    let without = post(server, &login, "/_search", &json!({})).await;
    let escaped = r#"{"\u0070it": {"id": "any"}}"#;
    let (name, value) = login;
    let request = server.post("/_search").add_header(name, value);
    let escaped = request.content_type("application/json").text(escaped).await;

    assert_eq!(answers, [(200, false), (403, true), (403, true)]);
    without.assert_status(StatusCode::FORBIDDEN);
    escaped.assert_status(StatusCode::FORBIDDEN);
}

/// As OpenSearch: permission to free them on their indices is enough.
#[tokio::test]
async fn a_point_in_time_is_freed_by_a_user_who_may_free_those_of_its_indices() {
    let (fixture, login) = restricted_by(&json!({})).await;
    let server = &fixture.server;
    admin(server, "PUT", "/secrets/_doc/1?refresh=true", &json!({})).await;
    let admins = as_user("admin");
    let open = |index: &'static str| {
        let admins = &admins;
        async move {
            let path = format!("/{index}/_search/point_in_time?keep_alive=1m");
            let opened: Value = post(server, admins, &path, &json!({})).await.json();
            opened["pit_id"].clone()
        }
    };
    let (own, other) = (open("people").await, open("secrets").await);
    let free = |ids: Value| {
        let request = server.delete("/_search/point_in_time");
        let request = request.add_header(login.0.clone(), login.1.clone());
        request.json(&json!({ "pit_id": ids }))
    };

    let refused = free(json!([own, other])).await;
    let after_refusal = post(server, &admins, "/_search", &json!({"pit": {"id": own}})).await;
    let freed = free(json!([own])).await;
    let after = post(server, &admins, "/_search", &json!({"pit": {"id": own}})).await;
    let (name, value) = login.clone();
    let every = server.delete("/_search/point_in_time/_all");
    let every = every.add_header(name, value).await;

    refused.assert_status(StatusCode::FORBIDDEN);
    let message =
        "no permissions for [indices:data/read/point_in_time/delete] and User [name=uhura";
    assert!(reason(&refused).starts_with(message), "{}", refused.text());
    after_refusal.assert_status_ok();
    freed.assert_status_ok();
    after.assert_status(StatusCode::NOT_FOUND);
    every.assert_status(StatusCode::FORBIDDEN);
}

/// As OpenSearch: those of every point in time need a permission on the cluster.
#[tokio::test]
async fn the_segments_of_a_point_in_time_are_shown_to_a_user_who_may_see_those_of_its_indices() {
    let (fixture, login) = restricted_by(&json!({})).await;
    let server = &fixture.server;
    admin(server, "PUT", "/secrets/_doc/1?refresh=true", &json!({})).await;
    let admins = as_user("admin");
    let mut ids = Vec::new();
    for index in ["people", "secrets"] {
        let path = format!("/{index}/_search/point_in_time?keep_alive=1m");
        let opened: Value = post(server, &admins, &path, &json!({})).await.json();
        ids.push(opened["pit_id"].clone());
    }
    let show = |path: &str, ids: &[Value]| {
        let request = server.get(&format!("/_cat/pit_segments{path}?h=index"));
        let request = request.add_header(login.0.clone(), login.1.clone());
        request.json(&json!({ "pit_id": ids }))
    };

    let own = show("", &ids[..1]).await;
    let both = show("", &ids).await;
    let hidden = show("", &[json!("_all")]).await;
    let every = show("/_all", &[]).await;

    own.assert_status_ok();
    let shown = own.text();
    assert!(
        !shown.is_empty() && shown.lines().all(|index| index == "people"),
        "{shown}"
    );
    let message =
        "no permissions for [indices:monitor/point_in_time/segments] and User [name=uhura";
    for refused in [both, hidden, every] {
        refused.assert_status(StatusCode::FORBIDDEN);
        assert!(reason(&refused).starts_with(message), "{}", refused.text());
    }
}

#[rstest]
#[case::documents(own(), json!({"1": whole("kirk", "111"), "3": whole("kirk", "333")}))]
#[case::fields(json!({"fls": ["~ssn", "~note"]}), json!({"1": {"owner": "kirk"}, "2": {"owner": "spock"}, "3": {"owner": "kirk"}}))]
#[case::masks(
    json!({"fls": ["~ssn", "~note"], "masked_fields": ["owner::/k.*/::***"]}),
    json!({"1": {"owner": "***"}, "2": {"owner": "spoc***"}, "3": {"owner": "***"}})
)]
#[tokio::test]
async fn a_reindex_copies_what_its_user_may_see(#[case] restriction: Value, #[case] copied: Value) {
    let (fixture, login) = restricted_by(&restriction).await;
    let server = &fixture.server;
    let body = json!({"source": {"index": "people"}, "dest": {"index": "copies-1"}});

    let answer = post(server, &login, "/_reindex", &body).await;

    answer.assert_status_ok();
    assert_eq!(stored(server, "copies-1").await, copied);
    let (name, value) = as_user("admin");
    let mapping = server
        .get("/copies-1/_mapping")
        .add_header(name, value)
        .await;
    let names_ssn = mapping.text().contains("ssn");
    assert_eq!(names_ssn, restriction.get("fls").is_none());
}

#[tokio::test]
async fn a_delete_by_query_deletes_only_what_its_user_may_see() {
    let (fixture, login) = restricted_by(&own()).await;
    let server = &fixture.server;
    let all = json!({"query": {"match_all": {}}});

    let answer = post(server, &login, "/people/_delete_by_query", &all).await;

    assert_eq!(answer.json::<Value>()["deleted"], 2, "{}", answer.text());
    let left = json!({"2": whole("spock", "222")});
    assert_eq!(stored(server, "people").await, left);
}

/// A hidden field is one the index does not have, so its values cannot be tried out.
#[tokio::test]
async fn a_delete_by_query_finds_nothing_by_a_hidden_field() {
    let (fixture, login) = restricted_by(&json!({"fls": ["~ssn"]})).await;
    let by_ssn = json!({"query": {"term": {"ssn": "111"}}});

    let answer = post(&fixture.server, &login, "/people/_delete_by_query", &by_ssn).await;

    let answer: Value = answer.json();
    assert_eq!(
        (&answer["total"], &answer["deleted"]),
        (&json!(0), &json!(0))
    );
}

#[tokio::test]
async fn an_update_by_query_updates_only_documents_its_user_may_see() {
    let (fixture, login) = restricted_by(&own()).await;
    let server = &fixture.server;

    let answer = post(server, &login, "/people/_update_by_query", &json!({})).await;

    assert_eq!(answer.json::<Value>()["updated"], 2, "{}", answer.text());
    let (name, value) = as_user("admin");
    let body = json!({"version": true, "sort": ["_id"]});
    admin(server, "POST", "/people/_refresh", &json!({})).await;
    let after: Value = post(server, &(name, value), "/people/_search", &body)
        .await
        .json();
    let versions: Vec<&Value> = (0..3)
        .map(|at| &after["hits"]["hits"][at]["_version"])
        .collect();
    assert_eq!(versions, [2, 1, 2]);
}

/// OpenSearch writes the documents back as the user reads them, which loses their hidden and masked values.
#[rstest]
#[case::hidden(json!({"fls": ["~ssn"]}))]
#[case::masked(json!({"masked_fields": ["ssn"]}))]
#[tokio::test]
async fn an_update_by_query_that_would_lose_fields_is_refused(#[case] restriction: Value) {
    let (fixture, login) = restricted_by(&restriction).await;
    let server = &fixture.server;
    let before = stored(server, "people").await;

    let refused = post(server, &login, "/people/_update_by_query", &json!({})).await;

    refused.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        reason(&refused),
        "indices:data/write/update/byquery would lose the fields that the user's roles hide or mask (fls, masked_fields) on [people]"
    );
    assert_eq!(stored(server, "people").await, before);
}

/// Document 1 was kirk's at the last refresh and is spock's now: its new version is for nobody who reads kirk's.
#[tokio::test]
async fn a_document_that_left_the_users_documents_is_neither_shown_nor_changed() {
    let (fixture, login) = restricted_by(&own()).await;
    let server = &fixture.server;
    let moved = whole("spock", "999");
    let settings = json!({"index": {"refresh_interval": "-1"}});
    admin(server, "PUT", "/people/_settings", &settings).await;
    admin(server, "PUT", "/people/_doc/1", &moved).await;
    let (name, value) = login.clone();
    let get = |path: &str| {
        let request = server.get(path);
        request.add_header(name.clone(), value.clone())
    };

    let read: Value = get("/people/_doc/1").await.json();
    let ids = json!({"ids": ["1"]});
    let many: Value = post(server, &login, "/people/_mget", &ids).await.json();
    let all = json!({"query": {"ids": {"values": ["1"]}}});
    let deleted = post(server, &login, "/people/_delete_by_query", &all).await;
    let refreshed = get("/people/_doc/1?refresh=true").await;

    let before = whole("kirk", "111");
    assert_eq!((&read["_version"], &read["_source"]), (&json!(1), &before));
    assert_eq!(many["docs"][0]["_source"], before);
    deleted.assert_status(StatusCode::CONFLICT);
    refreshed.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(stored(server, "people").await["1"], moved);
}
