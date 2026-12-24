//! Document- and field-level security (ADR 0040): user `kirk` reads only his own documents of `people`, without
//! their `ssn`, through every endpoint that reads documents; the endpoints that cannot apply that refuse him.
//! `changes.rs` has the change feed.

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Fixture, NEW_PASSWORD, as_login, as_user, fixture, reason};

/// The role: kirk's documents of `people`, without `ssn`.
fn own_documents() -> Value {
    json!({
        "cluster_permissions": [
            "cluster_composite_ops",
            "cluster:admin/opensearch/ql/sql/query",
            "cluster:admin/opensearch/ppl"
        ],
        "index_permissions": [{
            "index_patterns": ["people"],
            "dls": r#"{"term": {"owner": "${user.name}"}}"#,
            "fls": ["~ssn"],
            "allowed_actions": ["crud", "indices:admin/resize", "indices:admin/validate/query"]
        }]
    })
}

pub(super) async fn admin(server: &TestServer, method: &str, path: &str, body: &Value) {
    let (name, value) = as_user("admin");
    let request = match method {
        "PUT" => server.put(path),
        _ => server.post(path),
    };
    let response = request.add_header(name, value).json(body).await;
    assert!(
        response.status_code().is_success(),
        "{path}: {}",
        response.text()
    );
}

/// The fixture with `people` (documents 1 and 3 of kirk, 2 of spock) and user `kirk` with [`own_documents`].
pub(super) async fn people() -> (Fixture, (HeaderName, HeaderValue)) {
    let fixture = fixture();
    let server = &fixture.server;
    let mappings = json!({"mappings": {"properties": {
        "owner": {"type": "keyword"}, "ssn": {"type": "keyword"}, "note": {"type": "text"}
    }}});
    admin(server, "PUT", "/people", &mappings).await;
    for (id, owner, ssn) in [
        ("1", "kirk", "111"),
        ("2", "spock", "222"),
        ("3", "kirk", "333"),
    ] {
        let doc = json!({"owner": owner, "ssn": ssn, "note": format!("note of {owner}")});
        admin(server, "PUT", &format!("/people/_doc/{id}"), &doc).await;
    }
    admin(server, "POST", "/people/_refresh", &json!({})).await;
    let api = "/_plugins/_security/api";
    admin(
        server,
        "PUT",
        &format!("{api}/roles/own_documents"),
        &own_documents(),
    )
    .await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["own_documents"]});
    admin(server, "PUT", &format!("{api}/internalusers/kirk"), &user).await;
    (fixture, as_login("kirk", NEW_PASSWORD))
}

/// The ids of a search answer's hits, sorted, and whether the answer shows any `ssn` value.
fn hits(answer: &Value) -> (Vec<String>, bool) {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let mut ids: Vec<String> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().expect("id").to_owned())
        .collect();
    ids.sort_unstable();
    let text = answer.to_string();
    (
        ids,
        ["111", "222", "333"].iter().any(|ssn| text.contains(ssn)),
    )
}

#[rstest]
#[case::index_path("/people/_search")]
#[case::every_index("/_search")]
#[case::scroll("/people/_search?scroll=1m")]
#[tokio::test]
async fn a_search_shows_only_own_documents_without_hidden_fields(#[case] path: &str) {
    let (fixture, (name, value)) = people().await;
    let body = json!({"aggs": {"ssn": {"terms": {"field": "ssn"}}, "owner": {"terms": {"field": "owner"}}}});

    let answer: Value = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await
        .json();

    assert_eq!(hits(&answer), (vec!["1".to_owned(), "3".to_owned()], false));
    assert_eq!(answer["hits"]["total"]["value"], 2);
    assert_eq!(answer["aggregations"]["ssn"]["buckets"], json!([]));
    assert_eq!(
        answer["aggregations"]["owner"]["buckets"],
        json!([{"key": "kirk", "doc_count": 2}])
    );
}

/// What is significant is counted among the documents and read from the fields that the user may see.
#[rstest]
#[case::values(json!({"significant_terms": {"field": "owner", "min_doc_count": 1, "script_heuristic": {"script": "1"}}}), json!([["kirk", 2]]))]
#[case::hidden_values(json!({"significant_terms": {"field": "ssn", "min_doc_count": 0, "script_heuristic": {"script": "1"}}}), json!([]))]
#[case::values_of_no_document(json!({"significant_terms": {"field": "owner", "min_doc_count": 0, "script_heuristic": {"script": "1"}}}), json!([["kirk", 2]]))]
#[case::words(json!({"significant_text": {"field": "note", "min_doc_count": 1, "script_heuristic": {"script": "1"}}}), json!([["kirk", 2], ["note", 2], ["of", 2]]))]
#[case::hidden_words(json!({"significant_text": {"field": "note", "source_fields": ["ssn"], "min_doc_count": 1, "script_heuristic": {"script": "1"}}}), json!([]))]
#[tokio::test]
async fn significant_values_are_those_of_own_documents(
    #[case] aggregation: Value,
    #[case] expected: Value,
) {
    let (fixture, (name, value)) = people().await;

    let answer: Value = fixture
        .server
        .post("/people/_search")
        .add_header(name, value)
        .json(&json!({"size": 0, "aggs": {"x": aggregation}}))
        .await
        .json();

    let found = &answer["aggregations"]["x"];
    let row = |bucket: &Value| json!([bucket["key"], bucket["bg_count"]]);
    let buckets = found["buckets"].as_array().unwrap();
    assert_eq!(buckets.iter().map(row).collect::<Value>(), expected);
    if found.get("bg_count").is_some() {
        assert_eq!(found["bg_count"], 2);
    }
}

#[tokio::test]
async fn a_hidden_field_matches_nothing_and_msearch_applies_the_role() {
    let (fixture, (name, value)) = people().await;
    let lines = "{\"index\": \"people\"}\n{\"query\": {\"term\": {\"ssn\": \"111\"}}}\n{}\n{\"query\": {\"match_all\": {}}}\n";

    let answer: Value = fixture
        .server
        .post("/_msearch")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text(lines)
        .await
        .json();

    assert_eq!(hits(&answer["responses"][0]), (Vec::new(), false));
    assert_eq!(
        hits(&answer["responses"][1]),
        (vec!["1".to_owned(), "3".to_owned()], false)
    );
}

/// OpenSearch 3.10.1 with its security plugin answers the same: the query without the role's `dls`, which may name
/// what its user is not to know, and with an alias's filter.
#[rstest]
#[case::index("/people/_validate/query?explain=true", "note:note")]
#[case::every_shard("/people/_validate/query?explain=true&all_shards=true", "note:note")]
#[case::alias("/first/_validate/query?explain=true", "+note:note #note:of")]
#[tokio::test]
async fn validate_does_not_show_the_filter_of_the_role(#[case] path: &str, #[case] shown: &str) {
    let (fixture, (name, value)) = people().await;
    let alias = json!({"actions": [{"add": {
        "index": "people", "alias": "first", "filter": {"term": {"note": "of"}}
    }}]});
    admin(&fixture.server, "POST", "/_aliases", &alias).await;

    let answer: Value = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&json!({"query": {"match": {"note": "note"}}}))
        .await
        .json();

    assert_eq!(answer["valid"], true, "{answer}");
    assert_eq!(answer["explanations"][0]["explanation"], shown);
}

#[rstest]
#[case::index_path("/people/_count", "/count")]
#[case::every_index("/_count", "/count")]
#[case::cat("/_cat/count/people?format=json", "/0/count")]
#[tokio::test]
async fn a_count_counts_only_own_documents(#[case] path: &str, #[case] pointer: &str) {
    let (fixture, (name, value)) = people().await;

    let answer: Value = fixture
        .server
        .get(path)
        .add_header(name, value)
        .await
        .json();

    let count = answer.pointer(pointer).expect("count");
    assert!(count == &json!(2) || count == &json!("2"), "{answer}");
}

#[rstest]
#[case::own("SELECT * FROM people", StatusCode::OK)]
#[case::hidden_field("SELECT ssn FROM people", StatusCode::BAD_REQUEST)]
#[case::other_index("SELECT k FROM secrets", StatusCode::FORBIDDEN)]
#[tokio::test]
async fn sql_reads_only_own_documents_without_hidden_fields(
    #[case] statement: &str,
    #[case] status: StatusCode,
) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post("/_plugins/_sql")
        .add_header(name, value)
        .json(&json!({"query": statement}))
        .await;

    assert_eq!(response.status_code(), status, "{}", response.text());
    if status == StatusCode::OK {
        let answer: Value = response.json();
        let rows = answer["datarows"].to_string();
        assert_eq!(answer["total"], 2, "{answer}");
        assert!(!rows.contains("spock") && !rows.contains("111"), "{answer}");
    }
}

#[rstest]
#[case::grouped("SELECT owner, count(*) FROM people GROUP BY owner", StatusCode::OK, json!([["kirk", 2]]))]
#[case::counted("SELECT count(*) FROM people", StatusCode::OK, json!([[2]]))]
#[case::describe("DESCRIBE TABLES LIKE people", StatusCode::FORBIDDEN, Value::Null)]
#[tokio::test]
async fn sql_groups_only_own_documents_and_needs_mappings_to_describe(
    #[case] statement: &str,
    #[case] status: StatusCode,
    #[case] rows: Value,
) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post("/_plugins/_sql")
        .add_header(name, value)
        .json(&json!({"query": statement}))
        .await;

    assert_eq!(response.status_code(), status, "{}", response.text());
    if status == StatusCode::OK {
        assert_eq!(response.json::<Value>()["datarows"], rows);
    }
}

#[tokio::test]
async fn sql_cursor_pages_only_own_documents_for_their_owner() {
    let (fixture, (name, value)) = people().await;
    let server = &fixture.server;
    let query = json!({"query": "SELECT owner, note FROM people", "fetch_size": 1});

    let first: Value = server
        .post("/_plugins/_sql")
        .add_header(name.clone(), value.clone())
        .json(&query)
        .await
        .json();
    let cursor = json!({"cursor": first["cursor"]});
    let (admin, password) = as_user("admin");
    let stolen = server
        .post("/_plugins/_sql")
        .add_header(admin, password)
        .json(&cursor)
        .await;
    let second: Value = server
        .post("/_plugins/_sql")
        .add_header(name, value)
        .json(&cursor)
        .await
        .json();

    assert_eq!(
        stolen.status_code(),
        StatusCode::NOT_FOUND,
        "{}",
        stolen.text()
    );
    let owners: Vec<&Value> = [&first, &second]
        .iter()
        .map(|page| &page["datarows"][0][0])
        .collect();
    assert_eq!(owners, [&json!("kirk"), &json!("kirk")], "{first} {second}");
}

#[rstest]
#[case::rows("source=people | fields owner | sort owner", StatusCode::OK, json!([["kirk"], ["kirk"]]))]
#[case::grouped("source=people | stats count() by owner", StatusCode::OK, json!([[2, "kirk"]]))]
#[case::hidden_field("source=people | fields ssn", StatusCode::BAD_REQUEST, Value::Null)]
#[case::other_index("source=secrets", StatusCode::FORBIDDEN, Value::Null)]
#[tokio::test]
async fn ppl_reads_only_own_documents_without_hidden_fields(
    #[case] query: &str,
    #[case] status: StatusCode,
    #[case] rows: Value,
) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post("/_plugins/_ppl")
        .add_header(name, value)
        .json(&json!({"query": query}))
        .await;

    assert_eq!(response.status_code(), status, "{}", response.text());
    if status == StatusCode::OK {
        assert_eq!(response.json::<Value>()["datarows"], rows);
    }
}

#[tokio::test]
async fn a_get_finds_only_own_documents_without_hidden_fields() {
    let (fixture, (name, value)) = people().await;
    let server = &fixture.server;

    let own = server
        .get("/people/_doc/1")
        .add_header(name.clone(), value.clone())
        .await;
    let other = server
        .get("/people/_doc/2")
        .add_header(name.clone(), value.clone())
        .await;
    let checked = server
        .method(axum::http::Method::HEAD, "/people/_doc/2")
        .add_header(name.clone(), value.clone())
        .await;
    let many: Value = server
        .post("/people/_mget")
        .add_header(name.clone(), value.clone())
        .json(&json!({"ids": ["1", "2"]}))
        .await
        .json();
    let caps: Value = server
        .get("/people/_field_caps?fields=*")
        .add_header(name, value)
        .await
        .json();

    own.assert_status_ok();
    assert_eq!(
        own.json::<Value>()["_source"],
        json!({"owner": "kirk", "note": "note of kirk"})
    );
    other.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(other.json::<Value>()["found"], false);
    checked.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(
        many["docs"][0]["_source"],
        json!({"owner": "kirk", "note": "note of kirk"})
    );
    assert_eq!(many["docs"][1]["found"], false);
    assert!(caps["fields"].get("owner").is_some(), "{caps}");
    assert!(caps["fields"].get("ssn").is_none(), "{caps}");
}

#[rstest]
#[case::update("/people/_update/1", json!({"doc": {"note": "x"}}), "Update is not supported when FLS or DLS or Fieldmasking is activated")]
#[case::clone("/people/_clone/people", json!({}), "Resize is not supported when FLS or DLS or Fieldmasking is activated")]
#[case::delete_by_query("/people/_delete_by_query", json!({"query": {"match_all": {}}}), "indices:data/write/delete/byquery is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields) on [people]")]
#[case::update_by_query("/people/_update_by_query", json!({}), "indices:data/write/update/byquery is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields) on [people]")]
#[case::point_in_time("/people/_search/point_in_time?keep_alive=1m", json!({}), "indices:data/read/point_in_time/create is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields) on [people]")]
#[case::reindex("/_reindex", json!({"source": {"index": "people"}, "dest": {"index": "copy"}}), "_reindex is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields)")]
#[case::suggestions("/people/_search", json!({"suggest": {"s": {"text": "spook", "term": {"field": "owner"}}}}), "[suggest] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [people]")]
#[case::profile("/people/_search", json!({"profile": true}), "[profile] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [people]")]
#[case::scrolled_suggestions("/_search?scroll=1m", json!({"query": {"match_all": {}}, "suggest": {"s": {"text": "spook", "phrase": {"field": "owner"}}}}), "[suggest] is not supported by Edgewit yet for a user whose roles hide documents (dls) on [people]")]
#[case::pit_search("/_search", json!({"pit": {"id": "any"}}), "A point in time search is not supported by Edgewit yet for a user whose roles restrict documents or fields (dls, fls, masked_fields)")]
#[tokio::test]
async fn what_cannot_apply_the_role_is_refused(
    #[case] path: &str,
    #[case] body: Value,
    #[case] message: &str,
) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(reason(&response), message);
}

#[tokio::test]
async fn a_bulk_update_is_refused_and_other_operations_run() {
    let (fixture, (name, value)) = people().await;
    let lines = concat!(
        "{\"update\": {\"_index\": \"people\", \"_id\": \"1\"}}\n{\"doc\": {\"note\": \"x\"}}\n",
        "{\"index\": {\"_index\": \"people\", \"_id\": \"4\"}}\n{\"owner\": \"kirk\"}\n",
    );

    let answer: Value = fixture
        .server
        .post("/_bulk")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text(lines)
        .await
        .json();

    assert_eq!(answer["items"][0]["update"]["status"], 403);
    assert_eq!(
        answer["items"][0]["update"]["error"]["reason"],
        "Update is not supported when FLS or DLS or Fieldmasking is activated"
    );
    assert_eq!(answer["items"][1]["index"]["status"], 201);
}

/// OpenSearch shows the name of every field with a value that did not fit; Edgewit leaves the hidden ones out.
#[rstest]
#[case::search("/_search")]
#[case::document("/_doc/1")]
#[case::several("/_mget?ids")]
#[tokio::test]
async fn what_a_document_ignored_names_no_hidden_field(
    #[case] endpoint: &str,
    #[values(false, true)] refreshed: bool,
) {
    let (fixture, (name, value)) = people().await;
    let server = &fixture.server;
    let mappings = json!({
        "settings": {"index.mapping.ignore_malformed": true},
        "mappings": {"properties": {"ssn": {"type": "long"}, "age": {"type": "long"}}}
    });
    admin(server, "PUT", "/ages", &mappings).await;
    let role = json!({"index_permissions": [{
        "index_patterns": ["ages"], "fls": ["~ssn"], "allowed_actions": ["read"]
    }], "cluster_permissions": ["cluster_composite_ops"]});
    let api = "/_plugins/_security/api";
    admin(server, "PUT", &format!("{api}/roles/own_documents"), &role).await;
    let document = json!({"ssn": "x", "age": "y"});
    admin(server, "PUT", "/ages/_doc/1", &document).await;
    if refreshed || endpoint == "/_search" {
        admin(server, "POST", "/ages/_refresh", &json!({})).await;
    }

    let path = format!("/ages{endpoint}");
    let request = match endpoint {
        "/_mget?ids" => server.post("/ages/_mget").json(&json!({"ids": ["1"]})),
        _ => server.get(&path),
    };
    let answer: Value = request.add_header(name, value).await.json();
    let shown = match endpoint {
        "/_search" => &answer["hits"]["hits"][0],
        "/_doc/1" => &answer,
        _ => &answer["docs"][0],
    };

    assert_eq!(shown["_ignored"], json!(["age"]), "{answer}");
    assert_eq!(shown["_source"], json!({"age": "y"}));
}

#[rstest]
#[case::index("/people", "/people/mappings/properties", &["note", "owner"])]
#[case::mapping("/people/_mapping", "/people/mappings/properties", &["note", "owner"])]
#[case::field_mapping("/people/_mapping/field/ssn,o*,note", "/people/mappings", &["note", "owner"])]
#[tokio::test]
async fn mappings_leave_hidden_fields_out(
    #[case] path: &str,
    #[case] fields: &str,
    #[case] shown: &[&str],
) {
    let (fixture, (name, value)) = people().await;
    let mut role = own_documents();
    let index = &mut role["index_permissions"][0];
    index["allowed_actions"] = json!(["read", "indices:admin/get", "indices:admin/mappings/get"]);
    let roles = "/_plugins/_security/api/roles/own_documents";
    admin(&fixture.server, "PUT", roles, &role).await;

    let response = fixture.server.get(path).add_header(name, value).await;

    response.assert_status_ok();
    let answer: Value = response.json();
    let found = answer.pointer(fields).and_then(Value::as_object);
    let names: Vec<&String> = found.expect("fields").keys().collect();
    assert_eq!(names, shown, "{answer}");
}
