//! `/_plugins/_directquery`.

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, SOURCES};

const QUERY: &str = "POST /_plugins/_directquery/_query/prom";
const PROM: &str = "/_plugins/_directquery/_resources/prom";

fn of_range(query: &str) -> Value {
    let options =
        json!({"queryType": "range", "start": "1704067200", "end": "1704070800", "step": "15s"});
    json!({"query": query, "language": "promql", "options": options})
}

#[tokio::test]
async fn a_query_is_passed_on_as_it_is() {
    let app = App::start().await;

    let answer = app.ok(QUERY, Some(of_range("rate(up[5m]) > 0"))).await;

    let found = &answer["results"]["prom"];
    assert_eq!(found["resultType"], "matrix");
    assert_eq!(
        found["result"][0]["values"],
        json!([[1_704_067_200, "1"], [1_704_067_215.5, "2.5"]])
    );
    for id in ["queryId", "sessionId"] {
        assert_eq!(answer[id].as_str().map(str::len), Some(36), "{answer}");
    }
    let heard = app.heard();
    let uri = heard[0].uri.to_string();
    assert_eq!(
        uri,
        "/api/v1/query_range?query=rate%28up%5B5m%5D%29%20%3E%200&start=1704067200&end=1704070800&step=15s"
    );

    let instant = json!({
        "query": "up", "language": "PROMQL", "sessionId": "s",
        "options": {"queryType": "instant", "time": "1704067200"},
    });
    let answer = app.ok(QUERY, Some(instant)).await;
    assert_eq!(answer["sessionId"], "s");
    assert_eq!(answer["results"]["prom"]["resultType"], "vector");
    assert_eq!(app.heard()[0].uri, "/api/v1/query?query=up&time=1704067200");
}

/// OpenSearch answers with nothing where the error is.
#[tokio::test]
async fn a_query_that_fails_says_why() {
    let app = App::start().await;

    let answer = app.ok(QUERY, Some(of_range("broken"))).await;

    let why = answer["results"]["prom"]["error"]
        .as_str()
        .expect("an error");
    assert!(why.contains("parse error: unexpected end"), "{why}");
}

#[rstest]
#[case::no_query(QUERY, json!({}), "IllegalArgumentException", "Query is required")]
#[case::a_list(
    QUERY,
    json!([]),
    "IllegalArgumentException",
    "Error while parsing the direct query request: Failed to parse object: expecting token of type [START_OBJECT] \
     but found [START_ARRAY]"
)]
#[case::no_such_source(
    "POST /_plugins/_directquery/_query/nope",
    of_range("up"),
    "DataSourceClientException",
    "Data source does not exist: nope"
)]
#[case::its_own_data(
    "POST /_plugins/_directquery/_query/@opensearch",
    of_range("up"),
    "DataSourceClientException",
    "Unsupported data source type: OPENSEARCH"
)]
#[tokio::test]
async fn a_query_that_cannot_be_sent_is_refused(
    #[case] request: &str,
    #[case] body: Value,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let app = App::start().await;

    let said = app.wrong(request, Some(body)).await;

    assert_eq!(said, (400, kind.to_owned(), details.to_owned()));
    assert_eq!(app.heard().len(), 0);
}

#[tokio::test]
async fn nothing_is_asked_while_data_sources_are_off() {
    let app = App::start().await;
    app.set("plugins.query.datasources.enabled", json!(false))
        .await;

    for (request, body) in [
        (QUERY.to_owned(), Some(of_range("up"))),
        (format!("GET {PROM}/api/v1/labels"), None),
    ] {
        let why = "plugins.query.datasources.enabled setting is false";
        let expected = (400, "IllegalAccessException".to_owned(), why.to_owned());
        assert_eq!(app.wrong(&request, body).await, expected);
    }
}

#[rstest]
#[case::labels("api/v1/labels?match[]=up&match[]=down&pretty", json!(["instance", "job"]), "/api/v1/labels?match%5B%5D=up&match%5B%5D=down")]
#[case::metrics(
    "api/v1/metadata",
    json!({"pump_pressure": [{"type": "gauge", "help": "Pressure in bar", "unit": "bar"}]}),
    "/api/v1/metadata"
)]
#[case::rules("api/v1/rules?type=alert", json!({"groups": [{"name": "g", "rules": []}]}), "/api/v1/rules?type=alert")]
#[case::receivers("alertmanager/api/v2/receivers", json!([{"name": "team"}]), "/alertmanager/api/v2/receivers")]
#[tokio::test]
async fn what_a_server_knows_is_read(
    #[case] path: &str,
    #[case] expected: Value,
    #[case] asked: &str,
) {
    let app = App::start().await;

    let answer = app.ok(&format!("GET {PROM}/{path}"), None).await;

    assert_eq!(answer, json!({ "data": expected }));
    assert_eq!(app.heard()[0].uri, asked);
}

#[tokio::test]
async fn silences_and_rules_are_made_and_removed() {
    let app = App::start().await;
    let silences = format!("{PROM}/alertmanager/api/v2");

    let silence = Some(json!({"comment": "c"}));
    let answer = app.ok(&format!("POST {silences}/silences"), silence).await;
    assert_eq!(answer, json!({"data": [r#"{"silenceID":"s-1"}"#]}));
    let answer = app
        .ok(&format!("DELETE {silences}/silence/s%201"), None)
        .await;
    assert_eq!(answer, json!({"data": [r#"{"status":"success"}"#]}));
    let request = app.server.post(&format!("{PROM}/api/v1/rules/ns"));
    let answer = request.text("name: g\nrules: []\n").await;
    assert_eq!(
        answer.json::<Value>(),
        json!({"data": [r#"{"status":"success"}"#]})
    );

    let heard = app.heard();
    let methods: Vec<&str> = heard.iter().map(|heard| heard.method.as_str()).collect();
    assert_eq!(methods, ["POST", "DELETE", "POST"]);
    let kinds: Vec<_> = heard
        .iter()
        .map(|heard| heard.headers.get("content-type"))
        .collect();
    assert_eq!(kinds[0].expect("a type"), "application/json");
    assert_eq!(kinds[1], None);
    assert_eq!(kinds[2].expect("a type"), "application/yaml");
    let bodies: Vec<&str> = heard.iter().map(|heard| heard.body.as_str()).collect();
    assert_eq!(bodies, [r#"{"comment":"c"}"#, "", "name: g\nrules: []\n"]);
}

#[rstest]
#[case::nothing_of_this_name("GET", "api/v1/nope", false, "Invalid resource type: nope")]
#[case::without_a_body(
    "POST",
    "api/v1/rules/ns",
    false,
    "The write direct resource request must have a request in the body"
)]
#[case::alerts(
    "POST",
    "alertmanager/api/v2/alerts",
    true,
    "Invalid prometheus resource type: ALERTMANAGER_ALERTS"
)]
#[case::not_found(
    "GET",
    "alertmanager/api/v2/status",
    false,
    "Alertmanager request failed with code: 404. Error details: no such path"
)]
#[tokio::test]
async fn other_things_are_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] has_body: bool,
    #[case] expected: &str,
) {
    let app = App::start().await;
    let body = has_body.then(|| json!({"a": 1}));

    let (status, answer) = app.call(&format!("{method} {PROM}/{path}"), body).await;

    let error = &answer["error"];
    let said = error["details"].as_str().or(error["reason"].as_str());
    assert_eq!((status.as_u16(), said), (400, Some(expected)), "{answer}");
}

/// The Alertmanager can be elsewhere, with a login of its own.
#[tokio::test]
async fn an_alertmanager_has_its_own_login() {
    let app = App::bare().await;
    let source = json!({
        "alertmanager.uri": format!("{}/alertmanager/", app.url), "alertmanager.auth.type": "basicauth",
        "alertmanager.auth.username": "test-user", "alertmanager.auth.password": "changeme",
    });
    app.ok(
        &format!("POST {SOURCES}"),
        Some(app.source("prom", &source)),
    )
    .await;

    app.ok(&format!("GET {PROM}/alertmanager/api/v2/receivers"), None)
        .await;
    app.ok(&format!("GET {PROM}/api/v1/labels"), None).await;

    let heard = app.heard();
    assert_eq!(heard[0].uri, "/alertmanager/api/v2/receivers");
    assert_eq!(
        heard[0].headers["authorization"],
        "Basic dGVzdC11c2VyOmNoYW5nZW1l"
    );
    assert_eq!(heard[1].headers.get("authorization"), None);
}
