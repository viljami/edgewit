//! The change feed (ADR 0074) is the index action `indices:data/read/changes`, which OpenSearch's `read` grants. A user
//! whose roles hide documents or fields reads what they leave (ADR 0171).

use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD, as_login, as_user, fixture, indices, reason,
    restricted::{admin, people},
};

#[tokio::test]
async fn the_change_feed_needs_read_on_its_index() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("reader");

    fixture
        .server
        .get("/_edgewit/logs-a/_changes")
        .add_header(name.clone(), value.clone())
        .await
        .assert_status_ok();
    let denied = fixture
        .server
        .get("/_edgewit/secret/_changes")
        .add_header(name, value)
        .await;

    denied.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        reason(&denied),
        "no permissions for [indices:data/read/changes] and User [name=reader, backend_roles=[], requestedTenant=null]"
    );
}

async fn delete(server: &TestServer, path: &str) {
    let (name, value) = as_user("admin");
    server
        .delete(path)
        .add_header(name, value)
        .await
        .assert_status_ok();
}

/// Each change as `(_id, op, _source)`.
fn changes(answer: &Value) -> Vec<(&str, &str, &Value)> {
    answer["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .map(|change| {
            (
                change["_id"].as_str().expect("_id"),
                change["op"].as_str().expect("op"),
                &change["_source"],
            )
        })
        .collect()
}

#[tokio::test]
async fn a_restricted_user_reads_own_changes_and_how_many_are_hidden() {
    let (fixture, (name, value)) = people().await;
    let server = &fixture.server;
    let read = async |path: &str| -> Value {
        let answer = server
            .get(path)
            .add_header(name.clone(), value.clone())
            .await;
        answer.assert_status_ok();
        answer.json()
    };

    let first = read("/_edgewit/people/_changes").await;
    let source = json!({"owner": "kirk", "note": "note of kirk"});
    assert_eq!(
        changes(&first),
        [("1", "index", &source), ("3", "index", &source)]
    );
    assert_eq!((&first["hidden"], &first["next"]), (&json!(1), &json!("3")));

    // 1 goes to spock and 3 is deleted: neither may tell kirk an id, as he may never have seen it.
    let given = json!({"owner": "spock", "ssn": "111", "note": "given away"});
    admin(server, "PUT", "/people/_doc/1", &given).await;
    delete(server, "/people/_doc/3").await;
    admin(server, "POST", "/people/_refresh", &json!({})).await;
    let second = read("/_edgewit/people/_changes?since=3&wait_for_changes=true").await;
    assert_eq!(second["changes"], json!([]), "{second}");
    assert_eq!(
        (&second["hidden"], &second["next"]),
        (&json!(2), &json!("5"))
    );
}

#[tokio::test]
async fn hidden_changes_count_towards_the_size_of_a_page() {
    let (fixture, (name, value)) = people().await;

    let answer: Value = fixture
        .server
        .get("/_edgewit/people/_changes?size=2")
        .add_header(name, value)
        .await
        .json();

    assert_eq!(changes(&answer).len(), 1, "{answer}");
    assert_eq!(answer["hidden"], 1, "{answer}");
    assert_eq!(answer["next"], "2~3", "{answer}");
}

#[tokio::test]
async fn a_user_without_restrictions_sees_no_hidden_count() {
    let (fixture, _) = people().await;
    let (name, value) = as_user("admin");

    let answer: Value = fixture
        .server
        .get("/_edgewit/people/_changes")
        .add_header(name, value)
        .await
        .json();

    assert_eq!(changes(&answer).len(), 3, "{answer}");
    assert_eq!(answer.get("hidden"), None, "{answer}");
}

/// Hides fields alone, the one its document query reads included, and shows deletes: every document can be read.
#[rstest::rstest]
#[case::fields_alone(json!({"fls": ["~ssn"], "masked_fields": ["note"]}), 2)]
#[case::the_field_of_the_query(json!({"dls": r#"{"term": {"owner": "kirk"}}"#, "fls": ["~owner", "~ssn"]}), 1)]
#[tokio::test]
async fn hidden_and_masked_fields_do_not_reach_the_feed(
    #[case] mut grant: Value,
    #[case] documents: usize,
) {
    let (fixture, _) = people().await;
    let server = &fixture.server;
    grant["index_patterns"] = json!(["people"]);
    grant["allowed_actions"] = json!(["read"]);
    let api = "/_plugins/_security/api";
    let role = json!({"index_permissions": [grant]});
    admin(server, "PUT", &format!("{api}/roles/narrow"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["narrow"]});
    admin(server, "PUT", &format!("{api}/internalusers/bones"), &user).await;
    delete(server, "/people/_doc/3?refresh=true").await;
    let (name, value) = as_login("bones", NEW_PASSWORD);

    let answer: Value = server
        .get("/_edgewit/people/_changes")
        .add_header(name, value)
        .await
        .json();

    let read = changes(&answer);
    let written = read.iter().filter(|(_, op, _)| *op == "index").count();
    assert_eq!(written, documents, "{answer}");
    let deleted = read.iter().any(|(id, op, _)| (*id, *op) == ("3", "delete"));
    assert_eq!(deleted, answer.get("hidden").is_none(), "{answer}");
    let text = answer.to_string();
    assert!(!text.contains("ssn"), "{answer}");
    assert_eq!(
        text.contains("note of"),
        role["index_permissions"][0].get("masked_fields").is_none()
    );
}
