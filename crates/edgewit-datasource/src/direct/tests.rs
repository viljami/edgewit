use rstest::rstest;
use serde_json::{Value, json};

use super::Query;
use crate::Fault;

fn read(body: &Value) -> Result<Query, Fault> {
    Query::read(body.as_object().expect("an object"))
}

fn range(changes: &Value) -> Value {
    let mut options = json!({"queryType": "range", "start": "1", "end": "60", "step": "15s"});
    for (name, value) in changes.as_object().into_iter().flatten() {
        options[name] = value.clone();
    }
    json!({"query": "up", "language": "promql", "options": options})
}

fn instant(time: &Value) -> Value {
    json!({"query": "up", "language": "promql", "options": {"queryType": "INSTANT", "time": time}})
}

#[test]
fn a_range_and_a_moment_are_asked() {
    let pair = |name: &'static str, value: &str| (name, value.to_owned());
    let query = read(&range(&json!({}))).expect("a query");
    assert_eq!(
        (query.api, &query.source, &query.session),
        ("query_range", &None, &None)
    );
    assert_eq!(
        query.pairs,
        [
            pair("query", "up"),
            pair("start", "1"),
            pair("end", "60"),
            pair("step", "15s")
        ]
    );
    let mut body = instant(&json!("7"));
    body["sessionId"] = "s".into();
    body["datasource"] = "pumps".into();
    body["maxResults"] = 5.into();
    body["timeout"] = "9".into();
    body["nope"] = json!({});
    let query = read(&body).expect("a query");
    assert_eq!(query.api, "query");
    assert_eq!(
        (query.source.as_deref(), query.session.as_deref()),
        (Some("pumps"), Some("s"))
    );
    assert_eq!(
        query.pairs,
        [
            pair("query", "up"),
            pair("time", "7"),
            pair("limit", "5"),
            pair("timeout", "9")
        ]
    );
}

#[rstest]
#[case::nothing(json!({}), "Query is required")]
#[case::empty(json!({"query": ""}), "Query is required")]
#[case::language(json!({"query": "a"}), "Language type is required")]
#[case::other_language(json!({"query": "a", "language": "nope"}), "Error while parsing the direct query request: Invalid languageType: nope")]
#[case::sql(json!({"query": "a", "language": "sql"}), "A Prometheus data source is asked in [promql], not in [sql]")]
#[case::options(json!({"query": "a", "language": "promql"}), "Prometheus options are required for PROMQL queries")]
#[case::list(json!({"query": "a", "language": "promql", "options": []}), "Error while parsing the direct query request: [options] must be an object")]
#[case::kind(range(&json!({"queryType": "nope"})), "Error while parsing the direct query request: Unknown query type: nope")]
#[case::start(range(&json!({"start": null})), "Start and end times are required for range queries")]
#[case::end(range(&json!({"end": null})), "Start and end times are required for range queries")]
#[case::step(range(&json!({"step": ""})), "Step parameter is required for range queries")]
#[case::text(range(&json!({"start": "x"})), "Invalid time format: start and end must be numeric timestamps")]
#[case::before(range(&json!({"end": "1"})), "End time must be after start time")]
#[case::no_time(instant(&json!(null)), "Time parameter is required for instant queries")]
#[case::time(instant(&json!("x")), "Invalid time format: time must be a numeric timestamp")]
#[case::number(instant(&json!(5)), "Error while parsing the direct query request: [time] must be a text")]
#[case::most(json!({"maxResults": "x"}), "Error while parsing the direct query request: For input string: \"x\"")]
fn a_query_says_of_which_time(#[case] body: Value, #[case] why: &str) {
    assert_eq!(read(&body), Err(Fault::bad(why)));
}
