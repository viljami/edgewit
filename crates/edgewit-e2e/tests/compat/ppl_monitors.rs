//! Alerting monitors that ask with PPL (ADR 0459).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/ppl-monitors/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// What a message says about its run.
const SAYS: &str = "{{ctx.monitor.name}}|{{ctx.trigger.type}}|{{ctx.trigger.num_results_condition}}\
                    {{ctx.trigger.num_results_value}}|{{ctx.trigger.custom_condition}}|\
                    {{#ctx.ppl_query_results}}[{{level}} {{n}}]{{/ctx.ppl_query_results}}";

fn action() -> Value {
    json!({
        "id": "a1",
        "name": "tell",
        "destination_id": "nowhere",
        "message_template": {"source": SAYS, "lang": "mustache"},
        "throttle_enabled": false,
    })
}

/// The trigger `id` with these fields beside its names.
fn trigger(id: &str, more: &Value) -> Value {
    let mut trigger =
        json!({"id": id, "name": format!("trigger {id}"), "severity": "1", "actions": [action()]});
    let more = more.as_object().unwrap().clone();
    trigger.as_object_mut().unwrap().extend(more);
    json!({"ppl_trigger": trigger})
}

fn count(id: &str, sign: &str, value: i64) -> Value {
    trigger(
        id,
        &json!({"type": "number_of_results", "num_results_condition": sign, "num_results_value": value}),
    )
}

fn custom(id: &str, condition: &str) -> Value {
    trigger(
        id,
        &json!({"type": "custom", "custom_condition": condition}),
    )
}

/// It is off, so only `_execute` runs it.
fn monitor(query: &str, triggers: &Value) -> Value {
    json!({
        "type": "monitor",
        "name": "rows",
        "monitor_type": "ppl_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"ppl_input": {"query": query, "query_language": "ppl"}}],
        "triggers": triggers,
    })
}

/// An index with the rows `error 0`, `info 1`, `error 2`, `info 3` and `error 4`.
async fn rows() -> String {
    let index = unique_name("pplrows").replace('-', "_");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"level": {"type": "keyword"}, "n": {"type": "integer"}}},
    });
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    for n in 0..5 {
        let level = if n % 2 == 0 { "error" } else { "info" };
        let path = format!("/{index}/_doc/{n}?refresh=true");
        created("PUT", &path, &json!({"level": level, "n": n})).await;
    }
    index
}

fn row(n: i32) -> Value {
    json!({"level": if n % 2 == 0 { "error" } else { "info" }, "n": n})
}

/// What became of each trigger: whether it fired, its error, its rows and what its message says.
fn outcomes(run: &Value) -> Value {
    let triggers = run["trigger_results"].as_object().unwrap();
    let outcomes = triggers.iter().map(|(id, result)| {
        let message = result["action_results"]["a1"]["output"]["message"].clone();
        (
            id.clone(),
            json!([
                result["triggered"],
                result["error"],
                result["ppl_query_results"],
                message
            ]),
        )
    });
    Value::Object(outcomes.collect())
}

#[tokio::test]
async fn triggers_look_at_the_rows_of_the_query() {
    let index = rows().await;
    let query = format!("source={index} | sort n");
    let triggers = json!([
        count("few", "<", 5),
        count("all", "==", 5),
        custom("high", "where n > 2"),
        custom("none", "where n > 9"),
    ]);
    let path = format!("{MONITORS}/_execute?dryrun=true");
    let run = ok("POST", &path, Some(&monitor(&query, &triggers).to_string())).await;
    delete_index_quietly(&index).await;

    let all = [0, 1, 2, 3, 4].map(row);
    assert_eq!(
        run["input_results"],
        json!({"results": [], "ppl_num_results": 5, "ppl_query_results": all, "error": null})
    );
    let expected = json!({
        "few": [false, null, [], null],
        "all": [
            true, null, [],
            "rows|number_of_results|==5||[error 0][info 1][error 2][info 3][error 4]"
        ],
        "high": [true, null, [row(3), row(4)], "rows|custom||where n > 2|[info 3][error 4]"],
        "none": [false, null, [], null],
    });
    assert_eq!(outcomes(&run), expected);
}

#[tokio::test]
async fn a_condition_can_go_on_after_its_where() {
    let index = rows().await;
    let query = format!("source={index}");
    let triggers = json!([custom(
        "t",
        "where n > 0 | stats sum(n) as n by level | sort level"
    )]);
    let path = format!("{MONITORS}/_execute?dryrun=true");
    let run = ok("POST", &path, Some(&monitor(&query, &triggers).to_string())).await;
    delete_index_quietly(&index).await;

    // The monitor's own query is not asked when no trigger counts its rows.
    assert_eq!(
        run["input_results"],
        json!({"results": [], "ppl_num_results": 0, "ppl_query_results": [], "error": null})
    );
    let rows = &run["trigger_results"]["t"]["ppl_query_results"];
    assert_eq!(
        rows,
        &json!([{"level": "error", "n": 6}, {"level": "info", "n": 4}])
    );
}

#[tokio::test]
async fn rows_that_are_too_long_are_left_out() {
    let index = rows().await;
    let query = format!("source={index} | eval x = '{}'", "a".repeat(900));
    let triggers = json!([count("t", ">", 4)]);
    let path = format!("{MONITORS}/_execute?dryrun=true");
    let run = ok("POST", &path, Some(&monitor(&query, &triggers).to_string())).await;
    delete_index_quietly(&index).await;

    let instead = json!([{"message": "The PPL Query results were too large and thus excluded."}]);
    assert_eq!(run["input_results"]["ppl_num_results"], 5);
    assert_eq!(run["input_results"]["ppl_query_results"], instead);
    assert_eq!(run["trigger_results"]["t"]["triggered"], true);
}

#[tokio::test]
async fn a_query_that_fails_fires_and_says_why() {
    let query = "source=ppl_monitor_of_nothing";
    let triggers = json!([count("t", ">", 0)]);
    let path = format!("{MONITORS}/_execute?dryrun=true");
    let run = ok("POST", &path, Some(&monitor(query, &triggers).to_string())).await;

    assert_eq!(
        run["input_results"],
        json!({
            "results": [],
            "ppl_num_results": null,
            "ppl_query_results": [],
            "error": "no such index [ppl_monitor_of_nothing]",
        })
    );
    let why = "Did not receive a number of results from PPL query execution: t";
    let result = &run["trigger_results"]["t"];
    assert_eq!(
        json!([result["triggered"], result["error"]]),
        json!([true, why])
    );
}

#[tokio::test]
async fn a_stored_monitor_is_shown_and_its_alert_keeps_the_rows() {
    let index = rows().await;
    let query = format!("source={index} | where n < 2 | sort n");
    let mut written = monitor(
        &query,
        &json!([count("all", ">=", 2), custom("one", "where n > 0")]),
    );
    for at in 0..2 {
        written["triggers"][at]["ppl_trigger"]["actions"] = json!([]);
    }
    let made = created("POST", MONITORS, &written).await;
    let id = made["_id"].as_str().unwrap();
    let shown = ok("GET", &format!("{MONITORS}/{id}"), None).await;
    ok("POST", &format!("{MONITORS}/{id}/_execute"), None).await;
    let alerts =
        format!("{MONITORS}/alerts?monitorId={id}&sortString=trigger_name.keyword&sortOrder=asc");
    let alerts = ok("GET", &alerts, None).await;
    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    delete_index_quietly(&index).await;

    for monitor in [&made["monitor"], &shown["monitor"]] {
        assert_eq!(monitor["monitor_type"], "ppl_monitor");
        assert_eq!(monitor["inputs"], written["inputs"]);
        assert_eq!(monitor["triggers"], written["triggers"]);
    }
    let alerts = alerts["alerts"].as_array().unwrap().iter().map(|alert| {
        json!([
            alert["trigger_id"],
            alert["state"],
            alert["query"],
            alert["query_results"]
        ])
    });
    let expected = json!([
        ["all", "ACTIVE", query, [row(0), row(1)]],
        ["one", "ACTIVE", query, [row(1)]],
    ]);
    assert_eq!(Value::Array(alerts.collect()), expected);
}

fn input(input: &Value) -> Value {
    json!({"inputs": [input]})
}

fn triggers(more: &Value) -> Value {
    json!({"triggers": [trigger("t", more)]})
}

/// Refusals that need no index. `{index}` in a query is one that is there.
#[rstest]
#[case::no_trigger(json!({"triggers": []}), "PPL Monitor must include at least 1 trigger.")]
#[case::sql(
    input(&json!({"ppl_input": {"query": "select 1", "query_language": "sql"}})),
    "SQL queries are not supported. Please use a PPL query."
)]
#[case::no_query(
    input(&json!({"ppl_input": {"query_language": "ppl"}})),
    "Required value was null."
)]
#[case::no_input(json!({"inputs": []}), "Exactly 1 PPL query must be specified for PPL Monitor")]
#[case::other_input(
    input(&json!({"search": {"indices": ["x"], "query": {"query": {"match_all": {}}}}})),
    "Unsupported input [search] for PPL Monitor"
)]
#[case::other_trigger(
    json!({"triggers": [{"query_level_trigger": {
        "id": "q", "name": "q", "severity": "1", "actions": [],
        "condition": {"script": {"source": "return true", "lang": "painless"}},
    }}]}),
    "Incompatible trigger [q] for monitor type [ppl_monitor]"
)]
#[case::same_id(
    json!({"triggers": [count("a", ">", 0), count("a", ">", 1)]}),
    "Duplicate trigger id: a. Trigger ids must be unique."
)]
#[case::sign(
    json!({"triggers": [count("t", "=", 0)]}),
    "Invalid value for num_results_condition: =. Supported values are [>, >=, <, <=, ==, !=]"
)]
#[case::negative(
    json!({"triggers": [count("t", ">", -1)]}),
    "Number of results to check for cannot be negative."
)]
#[case::too_many_rows(
    json!({"triggers": [count("t", ">", 10_001)]}),
    "Trigger t checks for number of results threshold of 10001, but PPL Alerting is configured only to retrieve 10000 \
     query results maximum. Please lower the number of results value to one below this maximum value, or adjust the \
     cluster setting: plugins.alerting.ppl_query_results_max_datarows"
)]
#[case::unknown_type(
    triggers(&json!({"type": "x"})),
    "Invalid value for type: x. Supported values are [number_of_results, custom]"
)]
#[case::no_type(triggers(&json!({})), "Trigger condition type must be included")]
#[case::no_sign(
    triggers(&json!({"type": "number_of_results", "num_results_value": 1})),
    "if trigger condition is of type number_of_results, num_results_condition must be included."
)]
#[case::count_with_a_condition(
    triggers(&json!({
        "type": "number_of_results", "num_results_condition": ">", "num_results_value": 1,
        "custom_condition": "where n > 1",
    })),
    "if trigger condition is of type number_of_results, custom_condition must not be included."
)]
#[case::no_condition(
    triggers(&json!({"type": "custom"})),
    "if trigger condition is of type custom, custom_condition must be included."
)]
#[case::custom_with_a_value(
    triggers(&json!({"type": "custom", "custom_condition": "where n > 1", "num_results_value": 1})),
    "if trigger condition is of type custom, num_results_value must not be included."
)]
#[case::no_where(
    json!({"triggers": [custom("t", "stats count()")]}),
    "Custom condition for trigger trigger t is invalid, custom condition must be a valid PPL where statement."
)]
#[case::unknown_field(
    triggers(&json!({"type": "custom", "custom_condition": "where n > 1", "zz": 1})),
    "Unexpected field when parsing PPL Trigger: zz"
)]
#[case::unknown_index(
    input(&json!({"ppl_input": {"query": "source=ppl_monitor_of_nothing"}})),
    "PPL Query validation failed: no such index [ppl_monitor_of_nothing]"
)]
#[case::unknown_column(
    input(&json!({"ppl_input": {"query": "source={index} | where zz = 1"}})),
    "PPL Query validation failed: Field [zz] not found."
)]
#[case::unknown_column_of_a_condition(
    json!({"triggers": [custom("t", "where zz > 1")]}),
    "PPL Query validation failed: Field [zz] not found."
)]
#[tokio::test]
async fn a_monitor_that_could_not_run_is_refused(#[case] more: Value, #[case] reason: &str) {
    let index = rows().await;
    let mut body = monitor(&format!("source={index}"), &json!([count("t", ">", 0)]));
    let more = more.as_object().unwrap().clone();
    body.as_object_mut().unwrap().extend(more);
    let body = body.to_string().replace("{index}", &index);
    let answer = refused("POST", MONITORS, Some(&body)).await;
    delete_index_quietly(&index).await;
    assert_eq!(
        answer,
        (400, "alerting_exception".to_owned(), reason.to_owned())
    );
}

#[rstest]
#[case::as_long_as_allowed(2000, None)]
#[case::longer(2001, Some("PPL Query length must be at most 2000 but was 2001"))]
#[tokio::test]
async fn a_query_has_a_longest_length(#[case] length: usize, #[case] reason: Option<&str>) {
    let index = rows().await;
    let query = format!("source={index} | where level = ''");
    let filler = "a".repeat(length - query.len());
    let query = query.replace("''", &format!("'{filler}'"));
    let body = monitor(&query, &json!([count("t", ">", 0)]));
    let Some(reason) = reason else {
        let made = created("POST", MONITORS, &body).await;
        let id = made["_id"].as_str().unwrap();
        ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
        delete_index_quietly(&index).await;
        return;
    };
    let answer = refused("POST", MONITORS, Some(&body.to_string())).await;
    delete_index_quietly(&index).await;
    assert_eq!(answer.2, reason);
}
