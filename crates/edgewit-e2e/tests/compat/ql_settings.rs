//! The settings of SQL and PPL (ADR 0446), as far as they can be tried on a server that other tests use at the same time:
//! `edgewit/tests/sql_limits.rs` has the others.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings,
    index::{delete_index_quietly, unique_name},
    ppl_rows::put_docs,
    sql_functions::ppl,
};

pub const ALL_JOINS: &str = "plugins.calcite.all_join_types.allowed";

#[rstest]
#[case::rows("plugins.query.size_limit", json!(-1), "Failed to parse value [-1] for setting [{}] must be >= 0")]
#[case::rows_by_word("plugins.query.size_limit", json!("many"), "Failed to parse value [many] for setting [{}]")]
#[case::lists(
    "plugins.query.field_type_tolerance",
    json!("yes"),
    "Failed to parse value [yes] as only [true] or [false] are allowed."
)]
#[case::matches("plugins.ppl.rex.max_match.limit", json!(0), "Failed to parse value [0] for setting [{}] must be >= 1")]
#[case::samples(
    "plugins.ppl.pattern.max.sample.count",
    json!(-1),
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::buffer(
    "plugins.ppl.pattern.buffer.limit",
    json!(49_999),
    "Failed to parse value [49999] for setting [{}] must be >= 50000"
)]
#[case::joined_rows("plugins.ppl.join.subsearch_maxout", json!("1.5"), "Failed to parse value [1.5] for setting [{}]")]
#[case::cursor(
    "plugins.sql.cursor.keep_alive",
    json!("5"),
    "failed to parse setting [{}] with value [5] as a time value: unit is missing or unrecognized"
)]
#[case::time(
    "plugins.ppl.query.timeout",
    json!("5"),
    "failed to parse setting [{}] with value [5] as a time value: unit is missing or unrecognized"
)]
#[case::negative_time(
    "plugins.ppl.query.timeout",
    json!("-5s"),
    "failed to parse setting [{}] with value [-5s] as a time value: negative durations are not supported"
)]
#[tokio::test]
async fn values_that_no_statement_can_use_are_refused(
    #[case] name: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let settings = cluster_settings::lock().await;
    let body = json!({"persistent": {name: value}}).to_string();
    let answer = refused("PUT", "/_plugins/_query/settings", Some(&body)).await;
    drop(settings);

    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, kind, reason.replace("{}", name)));
}

const RIGHT_ALONE: &str = "[null,null,30],[null,null,40]";
const LEFT_ALONE: &str = r#"[3,"c",null],[4,null,null]"#;
const PAIRS: &str = r#"[1,"a",10],[2,"b",2],[2,"b",50],[5,"a",10]"#;

/// Joins of `left` and `right`, and their rows in any order.
const JOINS: &[(&str, &[&str])] = &[
    (
        "source=left | right join left=l right=r on l.k=r.k right | fields l.id, l.k, r.id",
        &[PAIRS, RIGHT_ALONE],
    ),
    (
        "source=left | full outer join left=l right=r on l.k=r.k right | fields l.id, l.k, r.id",
        &[PAIRS, LEFT_ALONE, RIGHT_ALONE],
    ),
    (
        "source=left | cross join left=l right=r on l.k=r.k right | fields l.id, l.k, r.id",
        &[PAIRS],
    ),
    (
        "source=left | join type=right k right | fields v, id, k, w",
        &[
            r#"[1,10,"a",400],[2,2,"b",200],[2,50,"b",500],[5,10,"a",400],[null,30,"z",300],[null,40,null,100]"#,
        ],
    ),
    (
        "source=left | join type=right max=1 k right | fields v, id, k, w",
        &[r#"[1,10,"a",400],[2,2,"b",200],[5,10,"a",400],[null,30,"z",300]"#],
    ),
    (
        "source=left | join type=full overwrite=false id, k right | fields v, id, k, w",
        &[
            r#"[1,1,"a",null],[2,2,"b",200],[3,3,"c",null],[4,4,null,null],[5,5,"a",null]"#,
            "[null,null,null,400],[null,null,null,300],[null,null,null,100],[null,null,null,500]",
        ],
    ),
];

fn sorted(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().cloned().unwrap_or_default();
    let mut rows: Vec<String> = rows.iter().map(Value::to_string).collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn right_full_and_cross_joins_may_be_allowed() {
    let prefix = format!("{}_", unique_name("ppl-all-joins").replace('-', "_"));
    let of = |number: &str| {
        json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
            "id": {"type": "integer"}, "k": {"type": "keyword"}, number: {"type": "integer"},
        }}})
    };
    let left = [
        json!({"id": 1, "k": "a", "v": 1}),
        json!({"id": 2, "k": "b", "v": 2}),
        json!({"id": 3, "k": "c", "v": 3}),
        json!({"id": 4, "v": 4}),
        json!({"id": 5, "k": "a", "v": 5}),
    ];
    let right = [
        json!({"id": 10, "k": "a", "w": 400}),
        json!({"id": 2, "k": "b", "w": 200}),
        json!({"id": 30, "k": "z", "w": 300}),
        json!({"id": 40, "w": 100}),
        json!({"id": 50, "k": "b", "w": 500}),
    ];
    put_docs(&format!("{prefix}left"), &of("v"), &left).await;
    put_docs(&format!("{prefix}right"), &of("w"), &right).await;
    let settings = cluster_settings::lock().await;
    cluster_settings::set(ALL_JOINS, &json!(true)).await;

    let mut answers = Vec::new();
    for (query, _) in JOINS {
        let query = query
            .replace("source=left", &format!("source={prefix}left"))
            .replace(" right |", &format!(" {prefix}right |"));
        answers.push(ppl(&query).await);
    }

    cluster_settings::set(ALL_JOINS, &Value::Null).await;
    drop(settings);
    for index in ["left", "right"] {
        delete_index_quietly(&format!("{prefix}{index}")).await;
    }
    for ((query, expected), (status, answer)) in JOINS.iter().zip(answers) {
        assert_eq!(status, 200, "{query}: {answer}");
        let expected: Value = serde_json::from_str(&format!("[{}]", expected.join(","))).unwrap();
        assert_eq!(sorted(&answer["datarows"]), sorted(&expected), "{query}");
    }
}

/// How many rows `statement` has, and its last one.
async fn end_of((language, statement): (&str, &str)) -> (usize, Value) {
    let body = json!({ "query": statement }).to_string();
    let answer = ok("POST", &format!("/_plugins/_{language}"), Some(&body)).await;
    let rows = answer["datarows"].as_array().cloned().unwrap_or_default();
    (rows.len(), rows.last().cloned().unwrap_or_default())
}

#[tokio::test]
async fn an_answer_may_have_more_rows_than_a_search() {
    let index = unique_name("ql-many").replace('-', "_");
    let mapped = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {"id": {"type": "integer"}}}});
    put_docs(&index, &mapped, &[]).await;
    let lines: Vec<String> = (0..10_001)
        .map(|id| format!("{{\"index\":{{}}}}\n{{\"id\":{id}}}\n"))
        .collect();
    ok(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(&lines.concat()),
    )
    .await;
    let statements = [
        ("sql", format!("SELECT id FROM {index} ORDER BY id")),
        ("ppl", format!("source={index} | sort id | fields id")),
        (
            "ppl",
            format!("source={index} | eval x = id + 1 | sort x | fields id"),
        ),
        (
            "ppl",
            format!("source={index} | stats count() by id | sort id | fields id"),
        ),
    ];
    let paged = format!("SELECT id FROM {index} ORDER BY id LIMIT 5 OFFSET 10000");
    let settings = cluster_settings::lock().await;

    let past = end_of(("sql", &paged)).await;
    let mut found = Vec::new();
    for limit in [Value::Null, json!(20_000)] {
        cluster_settings::set("plugins.query.size_limit", &limit).await;
        for (language, statement) in &statements {
            found.push(end_of((language, statement)).await);
        }
    }

    cluster_settings::set("plugins.query.size_limit", &Value::Null).await;
    drop(settings);
    delete_index_quietly(&index).await;
    let last = |count: usize| vec![(count, json!([count - 1])); statements.len()];
    assert_eq!(past, (1, json!([10_000])));
    assert_eq!(found, [last(10_000), last(10_001)].concat());
}
