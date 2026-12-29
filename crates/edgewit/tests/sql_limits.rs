//! The cluster settings of SQL and PPL (ADR 0446). OpenSearch 3.10.1 gave the expected answers, but where a test says
//! otherwise. The settings hold for the whole process, so this file runs alone in its own, one test at a time.

mod common;

use axum::http::Method;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::const_new(());

const LEFT: &[&str] = &[
    r#"{"id": 1, "k": "a", "v": 1, "a": [3, 1]}"#,
    r#"{"id": 2, "k": "b", "v": 2, "a": 5}"#,
    r#"{"id": 3, "k": "c", "v": 3, "a": []}"#,
    r#"{"id": 4, "v": 4}"#,
    r#"{"id": 5, "k": "a", "v": 5}"#,
];
const RIGHT: &[&str] = &[
    r#"{"id": 10, "k": "a", "w": 400}"#,
    r#"{"id": 2, "k": "b", "w": 200}"#,
    r#"{"id": 30, "k": "z", "w": 300}"#,
    r#"{"id": 40, "w": 100}"#,
    r#"{"id": 50, "k": "b", "w": 500}"#,
];

/// A server of its own with the indices `jl` and `jr`, and `settings`.
async fn alone(settings: Value) -> (MutexGuard<'static, ()>, AppServer) {
    let turn = TURN.lock().await;
    let server = server();
    let field = |kind: &str| json!({ "type": kind });
    let left = json!({
        "id": field("integer"), "k": field("keyword"), "v": field("integer"), "a": field("integer"),
    });
    let right = json!({"id": field("integer"), "k": field("keyword"), "w": field("integer")});
    create(&server, "jl", json!({ "properties": left }), LEFT).await;
    create(&server, "jr", json!({ "properties": right }), RIGHT).await;
    // Any change puts the defaults of the others in effect, in place of what the test before this one left.
    set(&server, json!({"plugins.sql.enabled": true})).await;
    if settings != json!({}) {
        set(&server, settings).await;
    }
    (turn, server)
}

async fn create(server: &AppServer, index: &str, mappings: Value, documents: &[&str]) {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    let made = server.put(&format!("/{index}")).json(&body).await;
    made.assert_status_ok();
    let lines: Vec<String> = documents
        .iter()
        .map(|document| format!("{{\"index\":{{}}}}\n{document}\n"))
        .collect();
    let path = format!("/{index}/_bulk?refresh=true");
    let written = server
        .post(&path)
        .add_header("content-type", "application/json")
        .bytes(lines.concat().into());
    written.await.assert_status_ok();
}

async fn set(server: &AppServer, settings: Value) {
    let body = json!({"transient": settings});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

/// The rows of `statement` in `language`, or the kind and details of its error.
async fn ask(server: &AppServer, language: &str, statement: &str) -> Value {
    let path = format!("/_plugins/_{language}");
    let body = json!({ "query": statement });
    let answer: Value = server.method(Method::POST, &path).json(&body).await.json();
    let error = &answer["error"];
    let refused = || json!([error["type"], error["details"]]);
    answer.get("datarows").cloned().unwrap_or_else(refused)
}

#[rstest]
#[case::sql("sql", "SELECT id FROM jl ORDER BY id", "[[1],[2],[3]]")]
#[case::larger_limit("sql", "SELECT id FROM jl ORDER BY id LIMIT 4", "[[1],[2],[3]]")]
#[case::smaller_limit("sql", "SELECT id FROM jl ORDER BY id LIMIT 2", "[[1],[2]]")]
#[case::offset(
    "sql",
    "SELECT id FROM jl ORDER BY id LIMIT 3 OFFSET 1",
    "[[2],[3],[4]]"
)]
#[case::groups(
    "sql",
    "SELECT k, count(*) FROM jl GROUP BY k ORDER BY k",
    r#"[[null,1],["a",2],["b",1]]"#
)]
#[case::totals_read_all("sql", "SELECT sum(id) FROM jl", "[[15]]")]
#[case::subqueries_read_all("sql", "SELECT sum(x) FROM (SELECT id AS x FROM jl) t", "[[15]]")]
#[case::ppl("ppl", "source=jl | sort id | fields id", "[[1],[2],[3]]")]
#[case::ppl_head(
    "ppl",
    "source=jl | sort id | head 4 from 1 | fields id",
    "[[2],[3],[4]]"
)]
#[case::ppl_groups(
    "ppl",
    "source=jl | stats count() by k | sort k | fields k",
    r#"[[null],["a"],["b"]]"#
)]
#[case::ppl_counts_all("ppl", "source=jl | head 4 | stats count()", "[[4]]")]
#[case::ppl_made("ppl", "makeresults count=5 | eval x=1 | fields x", "[[1],[1],[1]]")]
#[tokio::test]
async fn an_answer_has_the_most_rows_of_the_setting(
    #[case] language: &str,
    #[case] statement: &str,
    #[case] expected: &str,
) {
    let (_turn, server) = alone(json!({"plugins.query.size_limit": 3})).await;

    let rows = ask(&server, language, statement).await;

    assert_eq!(rows.to_string(), expected);
}

#[tokio::test]
async fn no_rows_are_answered_with_a_limit_of_zero() {
    let (_turn, server) = alone(json!({"plugins.query.size_limit": 0})).await;

    for (language, statement) in [
        ("sql", "SELECT id FROM jl"),
        ("sql", "SELECT sum(id) FROM jl"),
        ("sql", "SELECT 1"),
        ("ppl", "source=jl | fields id"),
        ("ppl", "source=jl | stats sum(id)"),
    ] {
        let rows = ask(&server, language, statement).await;
        assert_eq!(rows, json!([]), "{statement}");
    }
}

/// 10,001 documents: a search answers 10,000.
#[tokio::test]
async fn an_answer_may_have_more_rows_than_a_search() {
    let (_turn, server) = alone(json!({})).await;
    let documents: Vec<String> = (0..10_001)
        .map(|id| json!({ "id": id }).to_string())
        .collect();
    let documents: Vec<&str> = documents.iter().map(String::as_str).collect();
    let mappings = json!({"properties": {"id": {"type": "integer"}}});
    create(&server, "many", mappings, &documents).await;
    let count = async |language, statement| {
        let rows = ask(&server, language, statement).await;
        let rows = rows.as_array().cloned().unwrap_or_default();
        (rows.len(), rows.last().cloned())
    };
    let sql = "SELECT id FROM many ORDER BY id";
    let ppl = "source=many | sort id | fields id";
    let groups = "SELECT id, count(*) FROM many GROUP BY id";

    let usual = [count("sql", sql).await, count("ppl", ppl).await];
    let grouped = count("sql", groups).await.0;
    let past = count("sql", "SELECT id FROM many ORDER BY id LIMIT 5 OFFSET 9999").await;
    set(&server, json!({"plugins.query.size_limit": 20_000})).await;
    let more = [count("sql", sql).await, count("ppl", ppl).await];

    let last = |count: usize| (count, Some(json!([count - 1])));
    assert_eq!(usual, [last(10_000), last(10_000)]);
    assert_eq!(grouped, 10_000);
    assert_eq!(past, (2, Some(json!([10_000]))));
    assert_eq!(more, [last(10_001), last(10_001)]);
    assert_eq!(count("sql", groups).await.0, 10_001);
}

#[rstest]
#[case::numbers("a", "[3,1]", "3")]
#[case::objects("o", r#"[{"x":7},{"x":8}]"#, r#"{"x":7}"#)]
#[case::nested("n", r#"[{"x":9},{"x":10}]"#, r#"[{"x":9},{"x":10}]"#)]
#[case::null_first("k", r#"[null,"s"]"#, "null")]
#[case::position("p", r#"{"lat":2.0,"lon":1.0}"#, r#"{"lat":2.0,"lon":1.0}"#)]
#[tokio::test]
async fn a_field_shows_all_its_values_or_the_first(
    #[case] field: &str,
    #[case] all: &str,
    #[case] first: &str,
) {
    let (_turn, server) = alone(json!({})).await;
    let field_of = |kind: &str| json!({ "type": kind });
    let mappings = json!({"properties": {
        "a": field_of("integer"), "k": field_of("keyword"), "p": field_of("geo_point"),
        "o": {"properties": {"x": field_of("integer")}},
        "n": {"type": "nested", "properties": {"x": field_of("integer")}},
    }});
    let document =
        r#"{"a":[3,1],"k":[null,"s"],"p":[1.0,2.0],"o":[{"x":7},{"x":8}],"n":[{"x":9},{"x":10}]}"#;
    create(&server, "lists", mappings, &[document]).await;
    let sql = format!("SELECT {field} FROM lists");
    let ppl = format!("source=lists | fields {field}");

    for (is_on, expected) in [(true, all), (false, first)] {
        set(
            &server,
            json!({"plugins.query.field_type_tolerance": is_on}),
        )
        .await;
        for (language, statement) in [("sql", &sql), ("ppl", &ppl)] {
            let rows = ask(&server, language, statement).await;
            assert_eq!(rows[0][0].to_string(), expected, "{statement}");
        }
    }
}

const RIGHT_ALONE: &str = "[null,null,30],[null,null,40]";
const LEFT_ALONE: &str = r#"[3,"c",null],[4,null,null]"#;
const PAIRS: &str = r#"[1,"a",10],[2,"b",2],[2,"b",50],[5,"a",10]"#;

#[rstest]
#[case::right("type=right", &[PAIRS, RIGHT_ALONE])]
#[case::full("type=full", &[PAIRS, LEFT_ALONE, RIGHT_ALONE])]
#[case::cross("type=cross", &[PAIRS])]
#[tokio::test]
async fn all_joins_may_be_allowed(#[case] kind: &str, #[case] expected: &[&str]) {
    let (_turn, server) = alone(json!({})).await;
    let query =
        format!("source=jl | join {kind} left=l right=r on l.k=r.k jr | fields l.id,l.k,r.id");

    let refused = ask(&server, "ppl", &query).await;
    set(
        &server,
        json!({"plugins.calcite.all_join_types.allowed": true}),
    )
    .await;
    let rows = ask(&server, "ppl", &query).await;

    let name = kind.trim_start_matches("type=").to_uppercase();
    let why = format!(
        "Join type {name} is performance sensitive. Set plugins.calcite.all_join_types.allowed to true to enable it."
    );
    assert_eq!(refused, json!(["SemanticCheckException", why]));
    let expected: Value = serde_json::from_str(&format!("[{}]", expected.join(","))).unwrap();
    assert_eq!(sorted(&rows), sorted(&expected));
}

fn sorted(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().cloned().unwrap_or_default();
    let mut rows: Vec<String> = rows.iter().map(Value::to_string).collect();
    rows.sort();
    rows
}

/// A field that both sides have shows the search's value, or where it is not to be overwritten, that of the rows.
#[rstest]
#[case::overwritten("type=right k jr", r#"[[1,10,"a",400],[2,2,"b",200],[2,50,"b",500],[5,10,"a",400],[null,30,"z",300],[null,40,null,100]]"#)]
#[case::kept("type=right overwrite=false k jr", r#"[[1,1,"a",400],[2,2,"b",200],[2,2,"b",500],[5,5,"a",400],[null,null,null,300],[null,null,null,100]]"#)]
#[case::first_of_each(
    "type=right max=1 k jr",
    r#"[[1,10,"a",400],[2,2,"b",200],[5,10,"a",400],[null,30,"z",300]]"#
)]
#[case::full_on_all_names("type=full overwrite=false jr", r#"[[1,1,"a",null],[2,2,"b",200],[3,3,"c",null],[4,4,null,null],[5,5,"a",null],[null,null,null,400],[null,null,null,300],[null,null,null,100],[null,null,null,500]]"#)]
#[tokio::test]
async fn rows_of_the_search_that_meet_none_have_its_fields(
    #[case] join: &str,
    #[case] expected: &str,
) {
    let (_turn, server) = alone(json!({"plugins.calcite.all_join_types.allowed": true})).await;

    let query = format!("source=jl | fields v, id, k | join {join} | fields v, id, k, w");
    let rows = ask(&server, "ppl", &query).await;

    let expected: Value = serde_json::from_str(expected).unwrap();
    assert_eq!(sorted(&rows), sorted(&expected));
}

#[rstest]
#[case::inner(1, "join left=l right=r on l.k=r.k jr", "[[1],[5]]")]
#[case::of_a_search(1, "join left=l right=r on l.k=r.k [source=jr | where w>400]", "[[2]]")]
#[case::semi_reads_all(1, "join type=semi left=l right=r on l.k=r.k jr", "[[1],[2],[5]]")]
#[case::anti_reads_all(1, "join type=anti left=l right=r on l.k=r.k jr", "[[3]]")]
#[case::zero_is_all(0, "join left=l right=r on l.k=r.k jr", "[[1],[2],[2],[5]]")]
#[case::less_is_all(-1, "join left=l right=r on l.k=r.k jr", "[[1],[2],[2],[5]]")]
#[tokio::test]
async fn a_join_reads_the_most_rows_of_the_setting(
    #[case] most: i32,
    #[case] join: &str,
    #[case] expected: &str,
) {
    let (_turn, server) = alone(json!({"plugins.ppl.join.subsearch_maxout": most})).await;

    let query = format!("source=jl | {join} | fields l.id");
    let query = if join.contains("semi") || join.contains("anti") {
        query.replace("l.id", "id")
    } else {
        query
    };
    let rows = ask(&server, "ppl", &query).await;

    let expected: Value = serde_json::from_str(expected).unwrap();
    assert_eq!(sorted(&rows), sorted(&expected));
}

#[rstest]
#[case::listed(1, "where k in [source=jr | fields k]", "[[1],[5]]")]
#[case::after_its_commands(
    1,
    "where k in [source=jr | stats count() by k | sort - k | fields k]",
    "[]"
)]
#[case::two(2, "where k in [source=jr | fields k]", "[[1],[2],[5]]")]
#[case::named_around(
    1,
    "where k in [source=jr | where jr.k = jl.k | fields k]",
    "[[1],[5]]"
)]
#[case::several_values(
    1,
    "where (k, 1) in [source=jr | eval n = 1 | fields k, n]",
    "[[1],[5]]"
)]
#[case::any_row(1, "where exists [source=jr | where jr.k = jl.k]", "[[1],[2],[5]]")]
#[case::zero_is_all(0, "where k in [source=jr | fields k]", "[[1],[2],[5]]")]
#[tokio::test]
async fn an_in_looks_among_the_most_rows_of_the_setting(
    #[case] most: i32,
    #[case] condition: &str,
    #[case] expected: &str,
) {
    let (_turn, server) = alone(json!({"plugins.ppl.subsearch.maxout": most})).await;

    let query = format!("source=jl | {condition} | fields id");
    let rows = ask(&server, "ppl", &query).await;

    let expected: Value = serde_json::from_str(expected).unwrap();
    assert_eq!(sorted(&rows), sorted(&expected));
}

#[rstest]
#[case::two(2, r#"[["200","400"],["400","200","300","100","500"]]"#)]
#[case::zero_is_all(
    0,
    r#"[["100","200","300","400","500"],["400","200","300","100","500"]]"#
)]
#[tokio::test]
async fn values_keeps_the_first_that_it_finds(#[case] most: i32, #[case] expected: &str) {
    let (_turn, server) = alone(json!({"plugins.ppl.values.max.limit": most})).await;

    let rows = ask(&server, "ppl", "source=jr | stats values(w), list(w)").await;

    assert_eq!(rows[0].to_string(), expected);
}

#[rstest]
#[case::as_many_as_allowed(
    12,
    "max_match=12",
    r#"["1","2","3","4","5","6","7","8","9","1","2","3"]"#
)]
#[case::all_that_are_allowed(2, "max_match=0", r#"["1","2"]"#)]
#[case::too_many(
    2,
    "max_match=3",
    "Rex command max_match value (3) exceeds the configured limit (2). Consider using a smaller max_match value or \
     adjust the plugins.ppl.rex.max_match.limit setting."
)]
#[tokio::test]
async fn rex_finds_the_most_matches_of_the_setting(
    #[case] limit: u32,
    #[case] option: &str,
    #[case] expected: &str,
) {
    let (_turn, server) = alone(json!({"plugins.ppl.rex.max_match.limit": limit})).await;

    let query = format!(
        r#"source=jl | eval t="a1b2c3d4e5f6g7h8i9j1k2l3" | rex field=t "(?<d>\\d)" {option} | fields d | head 1"#
    );
    let rows = ask(&server, "ppl", &query).await;

    let shown = match &rows[1] {
        Value::String(why) => why.clone(),
        _ => rows[0][0].to_string(),
    };
    assert_eq!(shown, expected);
}

#[rstest]
#[case::usual(json!({}), "", r#"["user 1 in","<*> <*> <*>"]"#)]
#[case::brain(json!({"method": "brain"}), "", r#"["user 1 in","user <*> in"]"#)]
#[case::numbered(json!({"show.numbered.token": true}), "", r#"["user 1 in","<token1> <token2> <token3>"]"#)]
#[case::the_query_wins(json!({"method": "BRAIN"}), "method=simple_pattern", r#"["user 1 in","<*> <*> <*>"]"#)]
#[case::grouped(json!({"mode": "AGGREGATION", "max.sample.count": 1}), "", r#"["<*> <*> <*>",8,["user 1 in"]]"#)]
#[tokio::test]
async fn patterns_takes_its_options_from_the_settings(
    #[case] settings: Value,
    #[case] options: &str,
    #[case] expected: &str,
) {
    let settings = settings.as_object().unwrap().iter();
    let settings: Value = settings
        .map(|(name, value)| (format!("plugins.ppl.pattern.{name}"), value.clone()))
        .collect();
    let (_turn, server) = alone(settings.clone()).await;
    let documents: Vec<String> = (1..=8)
        .map(|user| json!({"t": format!("user {user} in")}).to_string())
        .collect();
    let documents: Vec<&str> = documents.iter().map(String::as_str).collect();
    let mappings = json!({"properties": {"t": {"type": "keyword"}}});
    create(&server, "lines", mappings, &documents).await;

    let shown = if settings["plugins.ppl.pattern.mode"].is_null() {
        " | fields t, patterns_field"
    } else {
        ""
    };
    let query = format!("source=lines | patterns t {options}{shown}");
    let rows = ask(&server, "ppl", &query).await;

    assert_eq!(rows[0].to_string(), expected);
}

/// OpenSearch refuses the same cursor with a 500.
#[tokio::test]
async fn a_cursor_lives_as_long_as_the_setting_says() {
    let (_turn, server) = alone(json!({"plugins.sql.cursor.keep_alive": "2d"})).await;
    let body = json!({"query": "SELECT id FROM jl", "fetch_size": 2});
    let first = async || {
        server
            .post("/_plugins/_sql")
            .json(&body)
            .await
            .json::<Value>()
    };

    let refused = first().await;
    set(&server, json!({"plugins.sql.cursor.keep_alive": "10m"})).await;
    let answered = first().await;

    let why = refused["error"]["details"].as_str().unwrap_or_default();
    assert!(
        why.contains("Keep alive for request (2d) is too large"),
        "{refused}"
    );
    assert!(answered["cursor"].is_string(), "{answered}");
}

#[rstest]
#[case::method(
    "plugins.ppl.pattern.method",
    "x",
    "Illegal plugins.ppl.pattern.method value [X]"
)]
#[case::buffer(
    "plugins.ppl.pattern.buffer.limit",
    "49999",
    "Failed to parse value [49999] for setting [plugins.ppl.pattern.buffer.limit] must be >= 50000"
)]
#[case::rows(
    "plugins.query.size_limit",
    "-1",
    "Failed to parse value [-1] for setting [plugins.query.size_limit] must be >= 0"
)]
#[case::matches(
    "plugins.ppl.rex.max_match.limit",
    "0",
    "Failed to parse value [0] for setting [plugins.ppl.rex.max_match.limit] must be >= 1"
)]
#[tokio::test]
async fn values_that_no_statement_can_use_are_refused(
    #[case] name: &str,
    #[case] value: &str,
    #[case] why: &str,
) {
    let (_turn, server) = alone(json!({})).await;

    let body = json!({"transient": {name: value}});
    let answer = server.put("/_plugins/_query/settings").json(&body).await;

    assert_eq!(answer.status_code(), 400);
    assert_eq!(answer.json::<Value>()["error"]["reason"], why);
}

/// OpenSearch interrupts its thread wherever it is, so its answers to this differ from one time to the next.
#[rstest]
#[case::sql("sql", "SELECT id FROM jl")]
#[case::ppl("ppl", "source=jl | fields id")]
#[tokio::test]
async fn a_statement_ends_when_its_time_is_over(#[case] language: &str, #[case] statement: &str) {
    let (_turn, server) = alone(json!({"plugins.ppl.query.timeout": "0ms"})).await;
    let body = json!({ "query": statement });
    let answer = server
        .post(&format!("/_plugins/_{language}"))
        .json(&body)
        .await;
    assert_eq!(answer.status_code(), 504);
    let reason = "Query execution timed out after 0s";
    let error = json!({
        "reason": reason, "details": reason, "type": "OpenSearchTimeoutException",
    });
    assert_eq!(answer.json::<Value>()["error"], error);
}
