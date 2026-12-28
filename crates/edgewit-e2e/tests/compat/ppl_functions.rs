//! PPL's functions of lists, JSON, texts, numbers and times, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0415 has
//! what it answers otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/functions/index/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::json;

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_function_lists::{EACH, FORMS, JSON, LISTS, REFUSED, WORDS},
    ppl_rows::{names, put_docs},
    sql_full_text::line,
    sql_functions::{lines, ppl},
};

/// Functions among commands.
const QUERIES: &[&str] = &[
    "source=rows | sort id | eval a = array(1, n) | eval r = mvmap(a, a * 10) | fields r",
    "source=rows | sort id | eval a = array('x', k) | eval r = mvmap(a, upper(a)) | fields r",
    "source=rows | sort id | eval a = array(1, 2) | eval r = mvmap(a, a + id) | fields r",
    "source=rows | sort id | eval a = array(1, 2) | eval r = mvmap(a, id) | fields r",
    "source=rows | sort id | eval a = array(1, 2) | eval r = mvmap(mvindex(a, 0, 0), a * 2) | fields r",
    "source=rows | sort id | eval a = array(1, 2) | eval r = mvindex(a, 0) + 1 | fields r",
    "source=rows | sort id | eval a = array(1, 2) | where array_length(a) > 1 | fields id",
    "source=rows | sort id | eval a = array(1, 2) | eval r = a | fields r, a",
    "source=rows | sort id | eval a = array(1, 2) | where a = array(1, 2) | fields r, a",
    "source=rows | sort id | stats values(k) as v | eval r = mvjoin(v, '-'), l = array_length(v), f = mvindex(v, 0)",
    "source=rows | sort id | stats values(n) as v | eval r = mvindex(v, 0), t = typeof(v)",
    "source=rows | sort id | stats list(n) as v | eval r = mvindex(v, 0), t = transform(v, x -> x)",
    "source=rows | sort id | eval a = array(id, n) | expand a | fields a",
    "source=rows | sort id | eval a = array(id, n) | mvexpand a | fields a",
    "source=rows | sort id | eval r = split(k, 'l') | mvexpand r | fields id, r",
    "source=rows | sort id | eval a = array(1, 2) | fields - a | fields id",
    "source=rows | sort id | where isblank(k) | fields id",
    "source=rows | sort id | where json_extract(j, 'a.b') = '1' | fields id",
    "source=rows | where cidrmatch(ip, '10.0.0.0/8') | fields id",
    "source=rows | where max(id, n) > 2 | sort id | fields id",
    "source=rows | sort id | eval r = json_extract(j, 'a.b') + 1 | fields r",
    "source=rows | sort id | eval r = json_object('k', array(id, n)) | fields r",
    "source=rows | sort id | head 1 | eval r = array(true, 'a') | fields r",
    "source=rows | sort id | head 1 | eval r = array(k, true) | fields r",
    "source=rows | sort id | head 1 | eval r = array(1.5, true) | fields r",
    "source=rows | sort id | head 1 | eval r = array(ts, 'a') | fields r",
    "source=rows | sort id | head 1 | eval r = coalesce(array(1), array(2)) | fields r",
    "source=rows | sort id | head 1 | eval r = cast(array(1, 2) as string) | fields r",
    "source=rows | sort id | head 1 | eval r = isnull(array(1)) | fields r",
    "source=rows | sort id | head 1 | eval r = md5(array('a')) | fields r",
];

/// An index of three documents: one with a value in each field, one with an empty text, and one with numbers only.
async fn rows() -> String {
    let index = unique_name("ppl-functions");
    let mapping = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "id": {"type": "integer"}, "n": {"type": "long"}, "k": {"type": "keyword"}, "tags": {"type": "keyword"},
        "ip": {"type": "ip"}, "ts": {"type": "date"}, "j": {"type": "keyword"},
    }}});
    let docs = [
        json!({"id": 1, "n": 5, "k": "blue", "tags": ["x", "y"], "ip": "10.1.1.1", "ts": "2024-01-02T03:04:05Z",
               "j": "{\"a\":{\"b\":1}}"}),
        json!({"id": 2, "k": "", "tags": "z", "ip": "192.168.0.1", "ts": "2024-07-02T13:04:05.123Z", "j": "[1,2]"}),
        json!({"id": 3, "n": -7}),
    ];
    put_docs(&index, &mapping, &docs).await;
    index
}

#[rstest]
#[case::lists("ppl_functions_of_lists", LISTS)]
#[case::each("ppl_functions_of_each_value", EACH)]
#[case::json("ppl_functions_of_json", JSON)]
#[case::words("ppl_functions_of_texts", WORDS)]
#[case::forms("ppl_functions_of_forms", FORMS)]
#[tokio::test]
async fn functions(#[case] name: &str, #[case] calls: &[&str]) {
    let index = rows().await;
    let mut answers = Vec::new();
    for some in calls.chunks(12) {
        let evals: Vec<String> = some
            .iter()
            .enumerate()
            .map(|(at, call)| format!("c{at} = {call}"))
            .collect();
        let shown: Vec<String> = (0..some.len()).map(|at| format!("c{at}")).collect();
        let query = format!(
            "source={index} | sort id | eval {} | fields {}",
            evals.join(", "),
            shown.join(", ")
        );
        answers.push(lines(some, &ppl(&query).await));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(name, answers.join("\n"));
}

#[tokio::test]
async fn functions_among_commands() {
    let index = rows().await;
    let mut answers = Vec::new();
    for query in QUERIES {
        let answer = ppl(&query.replacen("rows", &index, 1)).await;
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(
        "ppl_functions_among_commands",
        answers.join("\n").replace(&index, "rows")
    );
}

#[tokio::test]
async fn calls_that_cannot_be_computed_are_refused() {
    let index = rows().await;
    let mut answers = Vec::new();
    for call in REFUSED {
        let (status, body) = ppl(&format!("source={index} | sort id | eval r = {call}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{call}: {body}");
        let error = |key: &str| body["error"][key].as_str().unwrap_or_default().to_owned();
        answers.push(format!(
            "{call}\n    {}: {}",
            error("type"),
            error("details")
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!("ppl_functions_refuse", answers.join("\n"));
}
