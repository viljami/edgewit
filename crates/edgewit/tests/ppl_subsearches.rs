//! Searches in brackets in the conditions of PPL (ADR 0447). `edgewit-e2e`'s `ppl_subsearches.rs` asks OpenSearch the same.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const LIST: &str = include_str!("../../edgewit-core/src/ppl/table/within/searches.json");

async fn with_indices(list: &Value) -> AppServer {
    let server = server();
    for (name, index) in list["indices"].as_object().unwrap() {
        let name = name.to_lowercase();
        let body = json!({"mappings": {"properties": index["properties"]}});
        let created = server.put(&format!("/{name}")).json(&body).await;
        created.assert_status_ok();
        for doc in index["docs"].as_array().unwrap() {
            let path = format!("/{name}/_doc?refresh=true");
            let added = server.post(&path).json(doc).await;
            added.assert_status(StatusCode::CREATED);
        }
    }
    server
}

async fn ask(server: &AppServer, query: &str) -> (StatusCode, Value) {
    let mut query = query.to_owned();
    for name in ["LEFT", "RIGHT", "MANY", "OTHER"] {
        query = query.replace(name, &name.to_lowercase());
    }
    let answer = server.post("/_plugins/_ppl").json(&json!({"query": query}));
    let answer = answer.await;
    (answer.status_code(), answer.json())
}

fn sorted(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().into_iter().flatten();
    let mut rows: Vec<String> = rows.map(Value::to_string).collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn searches_in_brackets_answer_as_opensearchs() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let server = with_indices(&list).await;
    let mut wrong = Vec::new();
    for case in list["cases"].as_array().unwrap() {
        let query = case[0].as_str().unwrap();
        let (_, answer) = ask(&server, query).await;
        if answer["datarows"].is_null() || sorted(&answer["datarows"]) != sorted(&case[1]) {
            wrong.push(format!("{query}\n  {}\n  {answer}", case[1]));
        }
    }

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[rstest]
#[case::types_that_differ("where l in [source=OTHER | fields f] | fields l", json!([[2]]))]
#[case::a_field_of_the_same_eval(
    "eval m = 1, c = [source=OTHER | where l = m | fields w] | head 1 | fields c",
    json!([[1]])
)]
#[case::one_that_asks_another(
    "where l in [source=OTHER | where w in [source=OTHER | fields w] and OTHER.l = MANY.l | fields l] | fields l",
    json!([[1], [2], [3]])
)]
#[case::counted("stats count(eval(exists [source=OTHER | where OTHER.l = MANY.l])) as n", json!([[3]]))]
#[case::the_first_rows("sort - l | eval c = [source=OTHER | where OTHER.l = MANY.l | fields w] | head 2 | fields l, c", json!([[40, null], [5, null]]))]
#[case::a_described_index("describe MANY | where exists [source=OTHER | where l = 1] | stats count()", json!([[8]]))]
#[tokio::test]
async fn searches_answer_where_opensearch_fails(#[case] commands: &str, #[case] expected: Value) {
    let server = with_indices(&serde_json::from_str(LIST).unwrap()).await;
    let query = if commands.starts_with("describe") {
        commands.to_owned()
    } else {
        format!("source=MANY | {commands}")
    };
    let (status, answer) = ask(&server, &query).await;

    assert_eq!(
        (status, &answer["datarows"]),
        (StatusCode::OK, &expected),
        "{answer}"
    );
}

#[rstest]
#[case::no_index("where l in [source=nope | fields l]", 404, "no such index [nope]")]
#[case::no_field(
    "where l in [source=OTHER | fields nope]",
    400,
    "Field [nope] not found."
)]
#[case::no_field_around(
    "where exists [source=OTHER | where OTHER.l = MANY.x]",
    400,
    "Field [MANY.x] not found."
)]
#[case::two_levels_out(
    "where exists [source=OTHER | where OTHER.l = MANY.l | where exists [source=RIGHT | where RIGHT.id = OTHER.l]]",
    400,
    "A search in brackets in another cannot name fields of the rows around it after a command that does"
)]
#[case::two_rows(
    "where l = [source=OTHER | fields l]",
    400,
    "A search in brackets that stands for a value must have at most one row"
)]
#[case::in_a_foreach(
    "foreach l [eval <<FIELD>> = [source=OTHER | stats count()]]",
    400,
    "[[] is not a valid term at this part of the query: 'source=MANY | foreach l [eval <<FIELD>> = [' <-- HERE."
)]
#[tokio::test]
async fn searches_that_cannot_answer_are_refused(
    #[case] commands: &str,
    #[case] status: u16,
    #[case] details: &str,
) {
    let server = with_indices(&serde_json::from_str(LIST).unwrap()).await;
    let (found, answer) = ask(&server, &format!("source=MANY | {commands}")).await;

    let details = details.replace("MANY", "many");
    let shown = (found.as_u16(), answer["error"]["details"].as_str());
    assert_eq!(shown, (status, Some(details.as_str())), "{answer}");
}
