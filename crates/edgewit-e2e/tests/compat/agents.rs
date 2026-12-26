//! `_plugins/_ml/agents` and `_plugins/_ml/tools`: agents without a model, and the tools that they run.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/agents-tools/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/agents";

async fn done(method: &str, path: &str, body: &Value) -> Value {
    let body = Some(body.to_string()).filter(|body| body != "null");
    ok(method, path, body.as_deref()).await
}

/// Holds `answer` against the snapshot of the `case` of a test.
fn snapshot(test: &str, case: &str, answer: &Value) {
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_suffix(case);
    settings.bind(|| assert_json_snapshot!(test, answer));
}

/// Makes `agent`: its id.
async fn made(mut agent: Value) -> String {
    agent["name"] = json!("a");
    let made = done("POST", &format!("{API}/_register"), &agent).await;
    made["agent_id"].as_str().expect("an id").to_owned()
}

/// An index with two pumps.
async fn pumps() -> String {
    let index = unique_name("agents");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"text": {"type": "text"}, "n": {"type": "integer"}}},
    });
    done("PUT", &format!("/{index}"), &body).await;
    let docs = [
        ("1", json!({"text": "a \"pump\"\nleaks", "n": 5})),
        ("2", json!({"text": "b pump", "n": 6})),
    ];
    let lines = docs.map(|(id, doc)| format!("{}\n{doc}\n", json!({"index": {"_id": id}})));
    let path = format!("/{index}/_bulk?refresh=true");
    ok("POST", &path, Some(&lines.concat())).await;
    index
}

/// The status and the answer of the flow agent of `tools`.
async fn run(tools: &Value, parameters: &Value) -> (StatusCode, Value) {
    let id = made(json!({"type": "flow", "tools": tools})).await;
    let body = json!({"parameters": parameters}).to_string();
    call("POST", &format!("{API}/{id}/_execute"), Some(&body)).await
}

/// The one text that the agent of `tools` answers.
async fn said(tools: &Value, parameters: &Value) -> String {
    let (status, answer) = run(tools, parameters).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let parts = answer["inference_results"][0]["output"].as_array();
    let [part] = parts.expect("parts").as_slice() else {
        panic!("one part: {answer}")
    };
    assert_eq!(part["name"], "response");
    part["result"].as_str().expect("a text").to_owned()
}

/// The documents and the other objects of `text`, one in a line. OpenSearch writes `NaN` for no score.
fn objects(text: &str) -> Vec<Value> {
    let text = text.replace(":NaN", ":null");
    let lines = text.lines().filter(|line| !line.is_empty());
    lines
        .map(|line| serde_json::from_str(line).expect("an object"))
        .collect()
}

#[tokio::test]
async fn an_agent_is_kept() {
    let id = made(json!({
        "type": "flow", "description": "d", "app_type": "my_app",
        "tools": [{
            "type": "ListIndexTool", "name": "L", "description": "x", "parameters": {"a": 1, "b": {"c": true}},
            "config": {"q": "z"}, "include_output_in_agent_response": true,
        }],
        "parameters": {"p": [1, 2]}, "memory": {"type": "conversation_index", "window_size": 5},
        "llm": {"model_id": "m", "parameters": {"t": 0.5}},
    }))
    .await;
    let one = format!("{API}/{id}");
    let kept = done("GET", &one, &Value::Null).await;
    assert_eq!(kept["created_time"], kept["last_updated_time"]);
    let times = [".created_time", ".last_updated_time"];
    let shown = |agent: &Value| {
        let mut agent = agent.clone();
        for time in times {
            agent[&time[1..]] = json!("[time]");
        }
        agent
    };
    assert_json_snapshot!("an_agent", shown(&kept));
    let change = json!({"name": "b", "tools": [{"type": "IndexMappingTool"}]});
    let changed = done("PUT", &one, &change).await;
    assert_eq!(changed["result"], "updated");
    assert_eq!(changed["_index"], ".plugins-ml-agent");
    let kept = done("GET", &one, &Value::Null).await;
    assert_json_snapshot!("a_changed_agent", shown(&kept));
    let search = json!({"query": {"ids": {"values": [id]}}});
    let found = done("POST", &format!("{API}/_search"), &search).await;
    assert_eq!(found["hits"]["hits"][0]["_source"]["name"], "b");
    let gone = done("DELETE", &one, &Value::Null).await;
    assert_eq!(gone["result"], "deleted");
    let (status, answer) = call("GET", &one, None).await;
    let why = format!("Failed to find agent with the provided agent id: {id}");
    assert_eq!(
        (status.as_u16(), &answer["error"]["reason"]),
        (404, &json!(why))
    );
}

#[rstest]
#[case::no_name(json!({}), "Agent name can't be null")]
#[case::no_type(json!({"name": "a"}), "Agent type can't be null")]
#[case::another_type(json!({"name": "a", "type": "x"}), "Invalid Agent Type")]
#[case::an_empty_name(json!({"name": "", "type": "flow"}), "Agent name cannot be empty or exceed max length of 128 characters")]
#[case::no_model(json!({"name": "a", "type": "conversational"}), "We need model information for the conversational agent type")]
#[case::no_id_of_a_model(json!({"name": "a", "type": "conversational", "llm": {}}), "model id is null")]
#[case::the_same_tool_twice(json!({"name": "a", "type": "flow", "tools": [{"type": "A"}, {"type": "A"}]}), "Duplicate tool defined in agent configuration")]
#[case::a_tool_without_a_type(json!({"name": "a", "type": "flow", "tools": [{"name": "x"}]}), "tool type is null")]
#[tokio::test]
async fn an_agent_is_refused(#[case] agent: Value, #[case] why: &str) {
    let path = format!("{API}/_register");
    let (status, answer) = call("POST", &path, Some(&agent.to_string())).await;
    assert_eq!(
        (status.as_u16(), &answer["error"]["reason"]),
        (400, &json!(why))
    );
}

#[tokio::test]
async fn an_agent_keeps_its_type() {
    let id = made(json!({"type": "flow"})).await;
    let change = json!({"type": "conversational"}).to_string();
    let (status, answer) = call("PUT", &format!("{API}/{id}"), Some(&change)).await;
    let why = "Agent type cannot be updated";
    assert_eq!(
        (status.as_u16(), &answer["error"]["reason"]),
        (400, &json!(why))
    );
}

#[tokio::test]
async fn a_tool_lists_indices() {
    let index = pumps().await;
    let tools = json!([{"type": "ListIndexTool"}]);
    let text = said(&tools, &json!({"indices": [index]})).await;
    let lines: Vec<&str> = text.lines().collect();
    let titles = "row,health,status,index,uuid,pri(number of primary shards),rep(number of replica shards),\
                  docs.count(number of available documents),docs.deleted(number of deleted documents),\
                  store.size(store size of primary and replica shards),pri.store.size(store size of primary shards)";
    assert_eq!(lines[0], titles);
    let row: Vec<&str> = lines[1].split(',').collect();
    assert_eq!((lines.len(), row.len()), (2, 11));
    assert_eq!(row[..4], ["1", "green", "open", index.as_str()]);
    assert_eq!(row[5..9], ["1", "0", "2", "0"]);
}

#[tokio::test]
async fn a_tool_shows_mappings_and_settings() {
    let index = pumps().await;
    let tools = json!([{"type": "IndexMappingTool"}]);
    let text = said(&tools, &json!({"index": [index]})).await;
    let start = format!(
        "index: {index}\n\nmappings:\nproperties={{n={{type=integer}}, text={{type=text}}}}\n\n\nsettings:\n"
    );
    let settings = text.strip_prefix(&start).expect(&text);
    assert!(settings.contains("\nindex.number_of_replicas=0\nindex.number_of_shards=1\n"));
    assert!(settings.ends_with("\n\n\n"));
    let nothing = said(&tools, &json!({"q": index})).await;
    let why = "There were no results searching the index parameter [null].";
    assert_eq!(nothing, why);
}

#[tokio::test]
async fn a_tool_searches() {
    let index = pumps().await;
    let tools = json!([{"type": "SearchIndexTool"}]);
    let query = json!({"query": {"term": {"n": 6}}});
    let text = said(&tools, &json!({"index": index, "query": query})).await;
    let hit = |id: &str, source: Value, score: Value| json!({"_index": index, "_id": id, "_source": source, "_score": score});
    let (first, second) = (
        json!({"text": "a \"pump\"\nleaks", "n": 5}),
        json!({"text": "b pump", "n": 6}),
    );
    assert_eq!(objects(&text), [hit("2", second, json!(1.0))]);
    let query = json!({"size": 1, "sort": ["n"], "aggs": {"a": {"max": {"field": "n"}}}});
    let text = said(&tools, &json!({"input": {"index": index, "query": query}})).await;
    let most = json!({"aggregations": {"a": {"value": 6.0}}});
    assert_eq!(objects(&text), [hit("1", first, Value::Null), most]);
    let query = json!({"query": {"match": {"text": "zzz"}}});
    let nothing = said(&tools, &json!({"index": index, "query": query})).await;
    assert_eq!(nothing, "");
}

#[tokio::test]
async fn a_tool_answers_like_a_search() {
    let index = pumps().await;
    let parameters = json!({"index": index, "query": {"size": 0}, "return_raw_response": true});
    let (_, answer) = run(&json!([{"type": "SearchIndexTool"}]), &parameters).await;
    let part = &answer["inference_results"][0]["output"][0];
    assert_eq!(part["name"], "SearchIndexTool");
    let total = json!({"value": 2, "relation": "eq"});
    assert_eq!(part["dataAsMap"]["hits"]["total"], total);
}

#[tokio::test]
async fn tools_run_one_after_another() {
    let index = pumps().await;
    let find = json!({"index": index, "query": {"query": {"term": {"n": "${parameters.n}"}}}});
    let tools = json!([
        {"type": "SearchIndexTool", "name": "find", "include_output_in_agent_response": true,
         "parameters": {"input": find.to_string(), "output_filter": "$._source.text"}},
        {"type": "WriteToScratchPadTool", "parameters": {"notes": "n1"}},
        {"type": "ReadFromScratchPadTool"},
    ]);
    let (_, answer) = run(&tools, &json!({"n": 6})).await;
    assert_json_snapshot!("a_flow", answer);
    let chosen = json!({"n": 6, "selected_tools": ["WriteToScratchPadTool"]});
    let text = said(&tools, &chosen).await;
    assert_eq!(text, "Wrote to scratchpad: n1");
}

#[rstest]
#[case::no_index(json!([{"type": "SearchIndexTool"}]), json!({"index": "nope", "query": {"size": 1}}))]
#[case::no_query(json!([{"type": "SearchIndexTool"}]), json!({"index": "x"}))]
#[case::a_query_that_is_none(json!([{"type": "SearchIndexTool"}]), json!({"index": "x", "query": {"query": {"nope": {}}}}))]
#[case::no_index_to_list(json!([{"type": "ListIndexTool"}]), json!({"indices": ["nope"]}))]
#[case::no_index_to_show(json!([{"type": "IndexMappingTool"}]), json!({"index": "nope"}))]
#[case::no_tools(json!([]), json!({"index": "x"}))]
#[case::another_tool(json!([{"type": "NopeTool"}]), json!({"index": "x"}))]
#[case::no_agent(json!([{"type": "AgentTool"}]), json!({"index": "x"}))]
#[tokio::test]
async fn a_run_fails(#[case] tools: Value, #[case] parameters: Value) {
    let name = std::thread::current().name().map(str::to_owned);
    let name = name.expect("a name");
    let case = name.rsplit("::").next().expect("a case");
    let (status, answer) = run(&tools, &parameters).await;
    assert!(!status.is_success());
    snapshot("a_run_fails", &case[7..], &answer);
}

#[tokio::test]
async fn a_tool_runs_without_an_agent() {
    let index = pumps().await;
    let path = "/_plugins/_ml/tools/_execute/IndexMappingTool";
    let answer = done("POST", path, &json!({"parameters": {"index": [index]}})).await;
    let text = answer["inference_results"][0]["output"][0]["result"].as_str();
    assert!(
        text.expect("a text")
            .starts_with(&format!("index: {index}\n"))
    );
}

#[rstest]
#[case::agent("AgentTool")]
#[case::mapping("IndexMappingTool")]
#[case::list("ListIndexTool")]
#[case::model("MLModelTool")]
#[case::search("SearchIndexTool")]
#[case::notes("WriteToScratchPadTool")]
#[tokio::test]
async fn a_tool_is_described(#[case] name: &str) {
    let one = done("GET", &format!("/_plugins/_ml/tools/{name}"), &Value::Null).await;
    snapshot("a_tool_is_described", name, &one);
    let all = done("GET", "/_plugins/_ml/tools", &Value::Null).await;
    let mut all = all.as_array().expect("a list").iter();
    let found = all.find(|tool| tool["name"] == name).expect("the tool");
    assert_eq!(found["description"], one["description"]);
}
