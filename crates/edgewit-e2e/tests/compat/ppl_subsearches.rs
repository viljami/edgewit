//! Searches in brackets in the conditions of PPL (ADR 0447): `k in [source=b | fields k]`, `exists [source=b]`, and one that
//! answers a value.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/subquery/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_rows::put_docs,
    sql_functions::ppl,
};

/// Four indices, and queries on them with the rows that OpenSearch 3.10.1 answered.
const LIST: &str = include_str!("../../../edgewit-core/src/ppl/table/within/searches.json");

/// The indices of the list, each with the name that it has here.
async fn indices(list: &Value) -> Vec<(String, String)> {
    let mut names = Vec::new();
    for (name, index) in list["indices"].as_object().unwrap() {
        // A name in an expression has no hyphens.
        let own = unique_name(&format!("ppl-sub-{}", name.to_lowercase())).replace('-', "_");
        let body = json!({"mappings": {"properties": index["properties"]}});
        put_docs(&own, &body, index["docs"].as_array().unwrap()).await;
        names.push((name.clone(), own));
    }
    names
}

fn named(query: &str, names: &[(String, String)]) -> String {
    names.iter().fold(query.to_owned(), |query, (name, own)| {
        query.replace(name, own)
    })
}

async fn removed(names: &[(String, String)]) {
    for (_, own) in names {
        delete_index_quietly(own).await;
    }
}

fn sorted(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().into_iter().flatten();
    let mut rows: Vec<String> = rows.map(Value::to_string).collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn searches_in_brackets_answer_as_listed() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let names = indices(&list).await;
    let mut others = Vec::new();
    for case in list["cases"].as_array().unwrap() {
        let query = case[0].as_str().unwrap();
        let (_, answer) = ppl(&named(query, &names)).await;
        if answer["datarows"].is_null() || sorted(&answer["datarows"]) != sorted(&case[1]) {
            others.push(format!("{query}\n  {}\n  {answer}", case[1]));
        }
    }
    removed(&names).await;

    assert!(others.is_empty(), "{}", others.join("\n"));
}

const COLUMNS: &str = "The number of columns in the left hand side of an IN subquery does not match the number of columns in the output of subquery";

#[rstest]
#[case::two_columns(
    "where k in [source=RIGHT | fields id, k]",
    StatusCode::BAD_REQUEST,
    COLUMNS
)]
#[case::one_column(
    "where (id, k) in [source=RIGHT | fields k]",
    StatusCode::BAD_REQUEST,
    COLUMNS
)]
#[case::every_column("where id in [source=RIGHT]", StatusCode::BAD_REQUEST, COLUMNS)]
#[case::no_field(
    "where k in [source=RIGHT | fields nope]",
    StatusCode::BAD_REQUEST,
    "Field [nope] not found."
)]
#[case::no_field_around(
    "where exists [source=RIGHT | where RIGHT.k = nope]",
    StatusCode::BAD_REQUEST,
    "Field [nope] not found."
)]
#[case::no_index(
    "where k in [source=ppl-sub-nope | fields k]",
    StatusCode::NOT_FOUND,
    "no such index [ppl-sub-nope]"
)]
#[tokio::test]
async fn searches_in_brackets_that_cannot_answer_are_refused(
    #[case] commands: &str,
    #[case] status: StatusCode,
    #[case] details: &str,
) {
    let names = indices(&serde_json::from_str(LIST).unwrap()).await;
    let (found, answer) = ppl(&named(&format!("source=LEFT | {commands}"), &names)).await;
    removed(&names).await;

    let shown = (found, answer["error"]["details"].as_str());
    assert_eq!(shown, (status, Some(details)), "{answer}");
}
