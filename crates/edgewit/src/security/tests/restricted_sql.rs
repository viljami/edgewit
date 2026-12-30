//! SQL reads the documents and the fields that the user may read (ADR 0040), of every index that a statement names (ADR
//! 0331): `restricted.rs` has the user.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{as_user, restricted::people, teams::Teams};

#[rstest]
#[case::own("SELECT * FROM people", StatusCode::OK)]
#[case::hidden_field("SELECT ssn FROM people", StatusCode::BAD_REQUEST)]
#[case::other_index("SELECT k FROM secrets", StatusCode::FORBIDDEN)]
#[case::joined(
    "SELECT * FROM people p LEFT JOIN people q ON p._id = q._id",
    StatusCode::OK
)]
#[case::hidden_in_a_join(
    "SELECT p.note FROM people p JOIN people q ON p.ssn = q.ssn",
    StatusCode::BAD_REQUEST
)]
#[case::joined_index(
    "SELECT p.owner FROM people p JOIN secrets s ON p.owner = s.k",
    StatusCode::FORBIDDEN
)]
#[case::index_of_a_subquery(
    "SELECT p.owner FROM people p, (SELECT k FROM secrets LIMIT 1) AS s",
    StatusCode::FORBIDDEN
)]
#[case::index_of_a_condition(
    "SELECT * FROM people WHERE owner IN (SELECT k FROM secrets)",
    StatusCode::FORBIDDEN
)]
#[case::whether_there_is_one(
    "SELECT * FROM people WHERE EXISTS (SELECT * FROM secrets)",
    StatusCode::FORBIDDEN
)]
#[case::index_of_a_value("SELECT (SELECT count(*) FROM secrets) AS n", StatusCode::FORBIDDEN)]
#[case::index_in_the_value_of_an_in(
    "SELECT * FROM people WHERE (SELECT max(k) FROM secrets) IN (SELECT owner FROM people)",
    StatusCode::FORBIDDEN
)]
#[case::hidden_in_a_subquery(
    "SELECT * FROM people WHERE owner IN (SELECT ssn FROM people)",
    StatusCode::BAD_REQUEST
)]
#[case::own_in_a_subquery(
    "SELECT * FROM people WHERE owner IN (SELECT owner FROM people)",
    StatusCode::OK
)]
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
#[case::counted_in_a_subquery("SELECT (SELECT count(*) FROM people) AS n", StatusCode::OK, json!([[2]]))]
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
#[case::describe("describe people", StatusCode::FORBIDDEN)]
#[case::own_rows("makeresults | append [source=people | fields owner]", StatusCode::OK)]
#[case::other_index("makeresults | append [source=secrets]", StatusCode::FORBIDDEN)]
#[case::own_graph(
    "graphlookup people start='kirk' edge=owner-->owner as r",
    StatusCode::OK
)]
#[case::other_graph("graphlookup secrets start='x' edge=k-->k as r", StatusCode::FORBIDDEN)]
#[case::other_graph_of_rows(
    "source=people | graphlookup secrets start=owner edge=k-->k as r",
    StatusCode::FORBIDDEN
)]
#[case::hidden_edge(
    "graphlookup people start='kirk' edge=ssn-->owner as r",
    StatusCode::BAD_REQUEST
)]
#[tokio::test]
async fn ppl_without_a_source_needs_what_it_names(#[case] query: &str, #[case] status: StatusCode) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post("/_plugins/_ppl")
        .add_header(name, value)
        .json(&json!({ "query": query }))
        .await;

    assert_eq!(response.status_code(), status, "{}", response.text());
}

#[tokio::test]
async fn a_graph_holds_only_own_documents_without_hidden_fields() {
    let (fixture, (name, value)) = people().await;

    let answer: Value = fixture
        .server
        .post("/_plugins/_ppl")
        .add_header(name, value)
        .json(
            &json!({"query": "graphlookup people start='kirk' edge=owner-->owner as r \
            | expand r | eval owner = r.owner | fields owner, r"}),
        )
        .await
        .json();

    let rows = answer["datarows"].as_array().expect("rows");
    assert!(!rows.is_empty(), "{answer}");
    assert!(rows.iter().all(|row| row[0] == "kirk"), "{answer}");
    assert!(!answer.to_string().contains("ssn"), "{answer}");
}

#[rstest]
#[case::own("_sql", "SELECT owner FROM people", StatusCode::OK)]
#[case::hidden_field("_sql", "SELECT ssn FROM people", StatusCode::BAD_REQUEST)]
#[case::other_index("_sql", "SELECT k FROM secrets", StatusCode::FORBIDDEN)]
#[case::own_ppl("_ppl", "source=people | fields owner", StatusCode::OK)]
#[case::hidden_field_ppl("_ppl", "source=people | fields ssn", StatusCode::BAD_REQUEST)]
#[case::other_index_ppl("_ppl", "source=secrets", StatusCode::FORBIDDEN)]
#[tokio::test]
async fn an_explanation_needs_what_the_statement_needs(
    #[case] language: &str,
    #[case] statement: &str,
    #[case] status: StatusCode,
) {
    let (fixture, (name, value)) = people().await;

    let response = fixture
        .server
        .post(&format!("/_plugins/{language}/_explain"))
        .add_header(name, value)
        .json(&json!({"query": statement}))
        .await;

    assert_eq!(response.status_code(), status, "{}", response.text());
}

#[rstest]
#[case::may_see_it(&["cluster:admin/opensearch/ppl", "cluster:monitor/health"], 200)]
#[case::may_not(&["cluster:admin/opensearch/ppl"], 403)]
#[tokio::test]
async fn a_query_reads_the_health_with_the_rights_of_the_caller(
    #[case] permissions: &[&str],
    #[case] expected: u16,
) {
    let node = Teams::start().await;
    for (path, body) in [
        ("rolesmapping/worker", json!({"users": ["ann"]})),
        (
            "roles/watcher",
            json!({ "cluster_permissions": permissions }),
        ),
        ("rolesmapping/watcher", json!({"users": ["bob"]})),
    ] {
        let write = format!("PUT /_plugins/_security/api/{path}");
        node.ok("admin", &write, Some(body)).await;
    }

    let query = json!({"query": "rest '/_cluster/health'"});
    let (status, answer) = node.call("bob", "POST /_plugins/_ppl", Some(query)).await;

    assert_eq!(status, expected, "{answer}");
    let api = node.call("bob", "GET /_cluster/health", None).await;
    assert_eq!(api.0, expected);
    if let Some(shown) = answer["datarows"][0][0].as_str() {
        assert_eq!(serde_json::from_str::<Value>(shown).unwrap(), api.1);
    }
}
