//! `_plugins/_observability/object`: the notebooks, panels, queries and charts that OpenSearch Dashboards saves.
//! <https://docs.opensearch.org/3.10/observing-your-data/>

use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::{
    call::{call, ok, refused},
    index::unique_name,
};

const PATH: &str = "/_plugins/_observability/object";

/// Waits until the index of the objects can be read. OpenSearch makes it at the first request, and those that come right
/// after it fail; Edgewit makes it for the first object.
async fn ready() {
    static READY: OnceCell<()> = OnceCell::const_new();
    let ready = READY.get_or_init(|| async {
        call("GET", PATH, None).await;
        let id = unique_name("ready");
        let first = json!({"objectId": id, "savedQuery": {"name": id}});
        call("POST", PATH, Some(&first.to_string())).await;
        let health =
            "/_cluster/health/.opensearch-observability?wait_for_status=yellow&timeout=30s";
        ok("GET", health, None).await;
        delete(&[&id]).await;
    });
    ready.await;
}

async fn save(id: &str, kind: &str, content: Value) {
    let body = json!({"objectId": id, kind: content}).to_string();
    assert_eq!(ok("POST", PATH, Some(&body)).await, json!({"objectId": id}));
}

/// What `list` has, without the times.
async fn listed(list: &str) -> (Value, Vec<Value>) {
    let mut answer = ok("GET", &format!("{PATH}{list}"), None).await;
    let Value::Array(mut found) = answer["observabilityObjectList"].take() else {
        panic!("{answer}")
    };
    for object in &mut found {
        let object = object.as_object_mut().unwrap();
        for time in ["lastUpdatedTimeMs", "createdTimeMs"] {
            assert!(object.remove(time).unwrap().is_i64());
        }
    }
    (answer["totalHits"].take(), found)
}

/// The ids that `list` has.
async fn ids(list: &str) -> Vec<String> {
    let (_, found) = listed(list).await;
    let ids = found.iter().map(|object| object["objectId"].as_str());
    ids.map(|id| id.unwrap().to_owned()).collect()
}

async fn delete(ids: &[&str]) {
    let path = format!("{PATH}?objectIdList={}", ids.join(","));
    call("DELETE", &path, None).await;
}

fn notebook() -> Value {
    json!({
        "name": "Notes", "dateCreated": "a", "dateModified": "b", "backend": "c", "paragraphs": [{
            "output": [{"result": "r", "outputType": "MARKDOWN", "execution_time": "0 ms"}],
            "input": {"inputText": "%md", "inputType": "MARKDOWN"},
            "dateCreated": "d", "dateModified": "e", "id": "p",
        }],
    })
}

#[rstest]
#[case::notebook("notebook", notebook(), notebook())]
#[case::query(
    "savedQuery",
    json!({"name": 1.5, "query": true, "other": {"name": "x"},
        "selected_date_range": {"start": "now-1d", "end": "now", "text": ""},
        "selected_timestamp": {"name": "t", "type": "date"},
        "selected_fields": {"text": "", "tokens": [{"name": "a", "type": "b"}]}}),
    json!({"name": "1.5", "query": "true",
        "selected_date_range": {"start": "now-1d", "end": "now", "text": ""},
        "selected_timestamp": {"name": "t", "type": "date"},
        "selected_fields": {"text": "", "tokens": [{"name": "a", "type": "b"}]}})
)]
#[case::visualization(
    "savedVisualization",
    json!({"type": "bar", "user_configs": "{}", "sub_type": "metric", "units_of_measure": "ms"}),
    json!({"type": "bar", "user_configs": "{}", "sub_type": "metric", "units_of_measure": "ms"})
)]
#[case::panel(
    "operationalPanel",
    json!({"visualizations": [{"id": "v", "savedVisualizationId": "s", "x": "1", "y": 2.0, "w": 5, "h": 6}],
        "timeRange": {"from": "now-1d", "to": "now"}, "queryFilter": {"query": "a", "language": "ppl"}}),
    json!({"visualizations": [{"id": "v", "savedVisualizationId": "s", "x": 1, "y": 2, "w": 5, "h": 6}],
        "timeRange": {"from": "now-1d", "to": "now"}, "queryFilter": {"query": "a", "language": "ppl"}})
)]
#[case::application(
    "application",
    json!({"name": "A", "servicesEntities": ["s", 1, true], "traceGroups": []}),
    json!({"name": "A", "servicesEntities": ["s", "1", "true"], "traceGroups": []})
)]
#[case::timestamp(
    "timestamp",
    json!({"name": "t", "index": "i", "type": "timestamp", "dsl_type": "date"}),
    json!({"name": "t", "index": "i", "type": "timestamp", "dsl_type": "date"})
)]
#[tokio::test]
async fn an_object_is_saved_and_read(
    #[case] kind: &str,
    #[case] content: Value,
    #[case] kept: Value,
) {
    ready().await;
    let id = unique_name("saved");
    save(&id, kind, content).await;
    let expected = json!({"objectId": id, "tenant": "", kind: kept});
    assert_eq!(listed(&format!("/{id}")).await, (json!(1), vec![expected]));
    let deleted = ok("DELETE", &format!("{PATH}/{id}"), None).await;
    assert_eq!(deleted, json!({"deleteResponseList": {id: "OK"}}));
}

/// A change leaves the parts that it does not have, and the time at which the object was made.
#[tokio::test]
async fn an_object_is_changed() {
    ready().await;
    let id = unique_name("changed");
    let path = format!("{PATH}/{id}");
    save(&id, "savedQuery", json!({"name": "a", "query": "b"})).await;
    let times = async || {
        let object = &ok("GET", &path, None).await["observabilityObjectList"][0];
        let time = |name: &str| object[name].as_i64().unwrap();
        (time("createdTimeMs"), time("lastUpdatedTimeMs"))
    };
    let (made, first) = times().await;
    assert_eq!(made, first);

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let changed = ok("PUT", &path, Some(r#"{"savedQuery": {"name": "c"}}"#)).await;
    assert_eq!(changed, json!({"objectId": id}));
    let (still, later) = times().await;
    assert_eq!(still, made);
    assert!(later > first, "{later} after {first}");
    let (_, found) = listed(&format!("/{id}")).await;
    assert_eq!(found[0]["savedQuery"], json!({"name": "c", "query": "b"}));

    let other = refused("PUT", &path, Some(r#"{"notebook": {}}"#)).await;
    let reason = "Object type cannot be changed after creation";
    assert_eq!(other, (409, "status_exception".into(), reason.into()));
    let again = json!({"objectId": id, "notebook": {}}).to_string();
    let reason = format!("[{id}]: version conflict, document already exists (current version [2])");
    let expected = (409, "status_exception".into(), reason);
    assert_eq!(refused("POST", PATH, Some(&again)).await, expected);
    delete(&[&id]).await;
}

#[tokio::test]
async fn objects_are_listed() {
    ready().await;
    let word = unique_name("listed").replace('-', "");
    let [a, b, c] = ["c", "a", "b"].map(|name| format!("{word}{name}"));
    save(&a, "notebook", json!({"name": format!("{word} one")})).await;
    save(&b, "timestamp", json!({"name": format!("{word} two")})).await;
    save(&c, "timestamp", json!({"name": format!("{word} one")})).await;
    ok("POST", "/.opensearch-observability/_refresh", None).await;

    for (list, expected) in [
        (format!("?name={word}"), vec![&a, &b, &c]),
        (format!("?name={word}&sortOrder=DESC"), vec![&c, &b, &a]),
        (
            format!("?name={word}&sortField=createdTimeMs"),
            vec![&a, &b, &c],
        ),
        (format!("?name={word}&fromIndex=1&maxItems=1"), vec![&b]),
        (
            format!("?name={word}&fromIndex=x&maxItems=x"),
            vec![&a, &b, &c],
        ),
        (format!("?query={word}"), vec![&a, &b, &c]),
        (format!("?query=two&name={word}"), vec![&b]),
        (format!("?query={word}&objectType=notebook"), vec![&a]),
        (
            format!("?query={word}&objectType=timestamp,notebook"),
            vec![&a, &b, &c],
        ),
        (
            format!("?query={word}&objectType=timestamp&sortField=name"),
            vec![&c, &b],
        ),
        (format!("?query={word}&objectType=none,nope"), vec![]),
        (format!("?query={word}&createdTimeMs=1..2"), vec![]),
        (
            format!("?query={word}&createdTimeMs=1..99999999999999"),
            vec![&a, &b, &c],
        ),
        (format!("?query={word}&lastUpdatedTimeMs=1"), vec![]),
        (format!("?objectIdList={b},{a},{b}"), vec![&b, &a]),
        (format!("/{a}?objectIdList={b}"), vec![&b, &a]),
        (format!("/{a}?name=nothing&sortField=nothing"), vec![&a]),
    ] {
        assert_eq!(
            ids(&list).await,
            expected.into_iter().cloned().collect::<Vec<_>>(),
            "{list}"
        );
    }
    let (all, page) = listed(&format!("?name={word}&maxItems=2&fromIndex=2")).await;
    assert_eq!((all, page.len()), (json!(3), 1));

    let lost = format!("{PATH}?objectIdList={a},nope,none");
    let expected = "ObservabilityObject [nope, none] not found";
    for method in ["GET", "DELETE"] {
        let answer = refused(method, &lost, None).await;
        assert_eq!(answer, (404, "status_exception".into(), expected.into()));
    }
    let path = format!("{PATH}/{c}?objectIdList=,{a},{b}");
    let deleted = ok("DELETE", &path, None).await;
    assert_eq!(deleted, json!({"deleteResponseList": {a: "OK", b: "OK"}}));
    delete(&[&c]).await;
}

const ARGUMENT: &str = "illegal_argument_exception";
const STATUS: &str = "status_exception";

#[rstest]
#[case::missing("/nope", 404, STATUS, "ObservabilityObject nope not found")]
#[case::an_empty_id("?objectIdList=", 400, STATUS, "Validation Failed: 1: id is missing;")]
#[case::a_field("?sortField=x", 406, STATUS, "Field x not acceptable")]
#[case::an_order(
    "/nope?sortOrder=x",
    400,
    ARGUMENT,
    "No enum constant org.opensearch.search.sort.SortOrder.X"
)]
#[case::a_range(
    "?createdTimeMs=1..2..3",
    406,
    STATUS,
    "Invalid Range format 1..2..3, allowed format 'exact' or 'from..to'"
)]
#[case::numbers(
    "?maxItems=0&fromIndex=-1",
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: fromIndex is -ve;2: maxItems is not +ve;"
)]
#[case::a_parameter(
    "?tenant=x",
    400,
    ARGUMENT,
    "request [/_plugins/_observability/object] contains unrecognized parameter: [tenant]"
)]
#[tokio::test]
async fn a_list_is_refused(
    #[case] list: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    ready().await;
    let answer = refused("GET", &format!("{PATH}{list}"), None).await;
    assert_eq!(answer, (status, kind.into(), reason.into()));
}

const PARSING: &str = "parsing_exception";
const STATE: &str = "illegal_state_exception";

#[rstest]
#[case::no_body(None, 400, "parse_exception", "request body is required")]
#[case::no_object(Some("{}"), 400, ARGUMENT, "Object type field absent")]
#[case::unknown(Some(r#"{"x":{}}"#), 400, ARGUMENT, "Object type field absent")]
#[case::a_list(
    Some("[]"),
    400,
    PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::no_content(
    Some(r#"{"notebook":null}"#),
    400,
    PARSING,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NULL]"
)]
#[case::no_list(
    Some(r#"{"application":{"traceGroups":"a"}}"#),
    400,
    PARSING,
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_STRING]"
)]
#[case::no_text(
    Some(r#"{"savedQuery":{"name":null}}"#),
    500,
    STATE,
    "Can't get text on a VALUE_NULL at 1:23"
)]
#[case::no_number(
    Some(r#"{"operationalPanel":{"visualizations":[{"id":"a","savedVisualizationId":"b","x":"q"}]}}"#),
    400,
    "number_format_exception",
    "For input string: \"q\""
)]
#[case::no_range(
    Some(r#"{"savedQuery":{"selected_date_range":{}}}"#),
    400,
    ARGUMENT,
    "start field absent"
)]
#[case::no_tokens(
    Some(r#"{"savedQuery":{"selected_fields":{"text":""}}}"#),
    400,
    ARGUMENT,
    "tokens field absent"
)]
#[case::no_output(
    Some(r#"{"notebook":{"paragraphs":[{}]}}"#),
    400,
    ARGUMENT,
    "output field absent"
)]
#[case::labels(
    Some(r#"{"savedVisualization":{"selected_labels":[]}}"#),
    400,
    ARGUMENT,
    "labels field absent"
)]
#[case::an_empty_id(
    Some(r#"{"objectId":"","notebook":{}}"#),
    400,
    STATUS,
    "if _id is specified it must not be empty"
)]
#[tokio::test]
async fn an_object_is_refused(
    #[case] body: Option<&str>,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    ready().await;
    let answer = refused("POST", PATH, body).await;
    assert_eq!(answer, (status, kind.into(), reason.into()));
}

#[tokio::test]
async fn a_change_can_name_another_object() {
    ready().await;
    let body = r#"{"objectId": "nope", "notebook": {}}"#;
    let answer = refused("PUT", &format!("{PATH}/x"), Some(body)).await;
    let reason = "ObservabilityObject nope not found";
    assert_eq!(answer, (404, STATUS.into(), reason.into()));
}

#[rstest]
#[case::nothing("")]
#[case::commas("?objectIdList=,")]
#[tokio::test]
async fn a_deletion_needs_ids(#[case] list: &str) {
    ready().await;
    let (status, _) = call("DELETE", &format!("{PATH}{list}"), None).await;
    assert_eq!(status.as_u16(), 400);
}

#[tokio::test]
async fn a_node_tells_its_counts() {
    ready().await;
    ok("GET", PATH, None).await;
    let mut stats = ok("GET", "/_plugins/_observability/_local/stats", None).await;
    assert!(stats["request_total"].as_u64().unwrap() > 0, "{stats}");
    let names = |value: &Value| {
        let names: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        names
    };
    let exceptions = names(&stats["exception"].take());
    insta::assert_json_snapshot!(
        "observability_counts",
        json!({"counts": names(&stats), "exception": exceptions})
    );
}
