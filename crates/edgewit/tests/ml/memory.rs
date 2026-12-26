//! Conversations and their messages (ADR 0350), with the answers of OpenSearch 3.10.1, unless a test says something else.

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const MEMORY: &str = "/_plugins/_ml/memory";

/// Begins a conversation: its id.
async fn begin(app: &App, body: Value) -> String {
    let made = app.done(&format!("POST {MEMORY}"), body).await;
    made["memory_id"].as_str().expect("an id").to_owned()
}

/// Adds a message to the conversation `id`: the id of the message.
async fn say(app: &App, id: &str, message: Value) -> String {
    let made = app
        .done(&format!("POST {MEMORY}/{id}/messages"), message)
        .await;
    made["message_id"].as_str().expect("an id").to_owned()
}

/// The fields `name` of the list `list` at `path`.
async fn listed(app: &App, path: &str, (list, name): (&str, &str)) -> Vec<Value> {
    let answer = app.seen(&format!("{MEMORY}{path}")).await;
    let list = answer[list].as_array().expect("a list").iter();
    list.map(|one| one[name].clone()).collect()
}

#[rstest]
#[tokio::test]
async fn a_conversation_is_begun_changed_and_forgotten(#[future(awt)] app: App) {
    let given = json!({"name": "first", "application_type": "chat", "additional_info": {"a": 1}, "other": 1});
    let id = begin(&app, given).await;
    let one = format!("{MEMORY}/{id}");
    let shown = app.seen(&one).await;
    assert_eq!(shown["memory_id"], json!(id));
    assert_eq!(shown["create_time"], shown["updated_time"]);
    assert_json_snapshot!(shown, {".memory_id" => "[id]", ".create_time" => "[time]", ".updated_time" => "[time]"}, @r#"
    {
      "additional_info": {
        "a": 1
      },
      "create_time": "[time]",
      "memory_id": "[id]",
      "name": "first",
      "updated_time": "[time]"
    }
    "#);
    let change = json!({"name": "second", "additional_info": {"b": 2}, "create_time": 5});
    let changed = app.done(&format!("PUT {one}"), change).await;
    assert_eq!(
        (&changed["result"], &changed["_id"]),
        (&json!("updated"), &json!(id))
    );
    let shown = app.seen(&one).await;
    assert_eq!(shown["name"], json!("second"));
    assert_eq!(shown["additional_info"], json!({"a": 1, "b": 2}));
    let message = say(&app, &id, json!({"input": "q"})).await;
    let gone = app.done(&format!("DELETE {one}"), json!({})).await;
    assert_eq!(gone, json!({"success": true}));
    let not_found = |what: &str, id: &str| (404, format!("{what} [{id}] not found"));
    for (request, expected) in [
        (format!("GET {one}"), not_found("Memory", &id)),
        (format!("GET {one}/messages"), not_found("Memory", &id)),
        (format!("DELETE {one}"), not_found("Memory", &id)),
        (
            format!("GET {MEMORY}/message/{message}"),
            not_found("Message", &message),
        ),
    ] {
        let (status, answer) = app.call(&request, None).await;
        assert_eq!((status, reason(&answer).to_owned()), expected, "{request}");
        assert_eq!(answer["error"]["type"], "resource_not_found_exception");
    }
}

#[rstest]
#[tokio::test]
async fn the_conversation_that_changed_last_comes_first(#[future(awt)] app: App) {
    let list = ("memories", "name");
    assert!(listed(&app, "", list).await.is_empty());
    let first = begin(&app, json!({"name": "a"})).await;
    for name in ["b", " "] {
        begin(&app, json!({"name": name})).await;
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    assert_eq!(
        listed(&app, "", list).await,
        [json!(null), json!("b"), json!("a")]
    );
    // A message is a change.
    say(&app, &first, json!({"input": "q"})).await;
    assert_eq!(
        listed(&app, "", list).await,
        [json!("a"), json!(null), json!("b")]
    );
    let page = app
        .seen(&format!("{MEMORY}?max_results=2&next_token=1"))
        .await;
    assert_eq!(page["next_token"], json!(3));
    assert_eq!(page["memories"][1]["name"], json!("b"));
    let last = app
        .seen(&format!("{MEMORY}?max_results=2&next_token=2"))
        .await;
    assert_eq!(last.get("next_token"), None);
    let (status, answer) = app.call(&format!("POST {MEMORY}"), None).await;
    assert_eq!(
        (status, answer["memory_id"].is_string()),
        (200, true),
        "{answer}"
    );
}

#[rstest]
#[tokio::test]
async fn messages_come_in_their_order_and_steps_on_their_own(#[future(awt)] app: App) {
    let id = begin(&app, json!({"name": "a"})).await;
    let message = json!({
        "input": "How many?", "prompt_template": "p", "response": 2, "origin": "o",
        "additional_info": {"a": "b", "n": 5, "t": true}, "other": {"y": 1}, "parent_message_id": "x",
    });
    let first = say(&app, &id, message).await;
    for (at, step) in [(2, "two"), (1, "one")] {
        let step = json!({"input": step, "parent_message_id": first, "trace_number": at});
        say(&app, &id, step).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    // Without a parent it is no step.
    say(
        &app,
        &id,
        json!({"input": "And now?", "trace_number": 3, "response": " "}),
    )
    .await;
    let shown = app.seen(&format!("{MEMORY}/{id}/messages")).await;
    assert_json_snapshot!(shown, {
        ".messages[].memory_id" => "[id]", ".messages[].message_id" => "[id]",
        ".messages[].create_time" => "[time]", ".messages[].updated_time" => "[time]",
    }, @r#"
    {
      "messages": [
        {
          "additional_info": {
            "a": "b",
            "n": "5",
            "t": "true"
          },
          "create_time": "[time]",
          "input": "How many?",
          "memory_id": "[id]",
          "message_id": "[id]",
          "origin": "o",
          "prompt_template": "p",
          "response": "2",
          "updated_time": "[time]"
        },
        {
          "create_time": "[time]",
          "input": "And now?",
          "memory_id": "[id]",
          "message_id": "[id]",
          "updated_time": "[time]"
        }
      ]
    }
    "#);
    assert_eq!(shown["messages"][0]["message_id"], json!(first));
    let traces = format!("/message/{first}/traces");
    assert_eq!(
        listed(&app, &traces, ("traces", "input")).await,
        ["one", "two"]
    );
    assert_eq!(
        listed(&app, &traces, ("traces", "trace_number")).await,
        [1, 2]
    );
    let page = app
        .seen(&format!("{MEMORY}{traces}?max_results=1&next_token=1"))
        .await;
    assert_eq!(
        (&page["next_token"], &page["traces"][0]["input"]),
        (&json!(2), &json!("two"))
    );
}

#[rstest]
#[tokio::test]
async fn the_answer_of_a_message_can_change(#[future(awt)] app: App) {
    let id = begin(&app, json!({})).await;
    let message = json!({"input": "q", "response": "a", "additional_info": {"a": "b"}});
    let message = say(&app, &id, message).await;
    let one = format!("{MEMORY}/message/{message}");
    let change = json!({"response": "better", "input": "other", "additional_info": {"c": 1}});
    let changed = app.done(&format!("PUT {one}"), change).await;
    assert_eq!(changed["result"], json!("updated"));
    let shown = app.seen(&one).await;
    assert_eq!(
        (&shown["input"], &shown["response"]),
        (&json!("q"), &json!("better"))
    );
    assert_eq!(shown["additional_info"], json!({"a": "b", "c": "1"}));
}

#[rstest]
#[tokio::test]
async fn conversations_and_messages_are_searched(#[future(awt)] app: App) {
    let ids = |found: &Value| {
        let hits = found["hits"]["hits"].as_array().expect("hits").iter();
        hits.map(|hit| hit["_id"].clone()).collect::<Vec<_>>()
    };
    let search = json!({"query": {"match": {"name": "pumps"}}});
    let none = app
        .done(&format!("GET {MEMORY}/_search"), search.clone())
        .await;
    assert!(ids(&none).is_empty());
    let pumps = begin(&app, json!({"name": "about pumps"})).await;
    let other = begin(&app, json!({"name": "about fish"})).await;
    let found = app.done(&format!("POST {MEMORY}/_search"), search).await;
    assert_eq!(ids(&found), [json!(pumps)]);
    let hit = &found["hits"]["hits"][0];
    assert_eq!(hit["_index"], json!(".plugins-ml-memory-meta"));
    assert!(hit["_version"].is_u64() && hit["_seq_no"].is_u64(), "{hit}");
    let leaks = say(&app, &pumps, json!({"input": "Why does it leak?"})).await;
    say(&app, &pumps, json!({"input": "Thanks"})).await;
    say(&app, &other, json!({"input": "Can it leak?"})).await;
    let search = json!({"query": {"match": {"input": "leak"}}, "aggs": {"all": {"value_count": {"field": "memory_id"}}}});
    let found = app
        .done(&format!("POST {MEMORY}/{pumps}/_search"), search)
        .await;
    assert_eq!(ids(&found), [json!(leaks)]);
    assert_eq!(found["aggregations"]["all"]["value"], json!(1));
    let found = app
        .done(&format!("GET {MEMORY}/{pumps}/_search"), json!({}))
        .await;
    assert_eq!(ids(&found).len(), 2);
}

const EMPTY: &str = "At least one of the following parameters must be non-empty: input, prompt_template, response, origin, additional_info";

/// Where the answer of OpenSearch is an exception of Java, Edgewit says what is wrong.
#[rstest]
#[case::a_name_that_is_a_number("POST", "", json!({"name": 5}), "[name] must be a string")]
#[case::info_that_is_a_text("POST", "", json!({"name": "a", "additional_info": "x"}), "[additional_info] must be an object")]
#[case::a_conversation_that_is_a_list("POST", "", json!([]), "a conversation must be an object")]
#[case::no_change("PUT", "/ID", json!(null), "Failed to update conversation: Request body is empty")]
#[case::no_message("POST", "/ID/messages", json!(null), "request body is required")]
#[case::a_message_that_is_a_list("POST", "/ID/messages", json!([]), "a message must be an object")]
#[case::an_empty_message("POST", "/ID/messages", json!({}), EMPTY)]
#[case::a_blank_message("POST", "/ID/messages", json!({"input": " ", "additional_info": {}, "trace_number": 1}), EMPTY)]
#[case::a_text_that_is_a_list("POST", "/ID/messages", json!({"input": ["x"]}), "[input] must be a text")]
#[case::a_parent_that_is_a_list("POST", "/ID/messages", json!({"input": "x", "parent_message_id": []}), "[parent_message_id] must be a text")]
#[case::info_that_is_deep("POST", "/ID/messages", json!({"additional_info": {"q": ["a"]}}), "[additional_info] must be an object of texts")]
#[case::a_place_that_is_a_text("POST", "/ID/messages", json!({"input": "x", "trace_number": "1"}), "Integer value passed as String")]
#[case::no_change_of_a_message("PUT", "/message/ID", json!(null), "Failed to update interaction: Request body is empty")]
#[case::an_answer_that_is_a_list("PUT", "/message/ID", json!({"response": []}), "[response] must be a text")]
#[case::no_conversations("GET", "?max_results=0", json!(null), "Validation Failed: 1: Can't list 0 or negative conversations;")]
#[case::less_than_no_conversations("GET", "?max_results=-1", json!(null), "Validation Failed: 1: Can't list 0 or negative conversations;")]
#[case::a_page_that_is_a_word("GET", "?max_results=x", json!(null), "For input string: \"x\"")]
#[case::another_parameter("GET", "?x=1", json!(null), "request [/_plugins/_ml/memory] contains unrecognized parameter: [x]")]
#[case::no_messages("GET", "/ID/messages?max_results=0", json!(null), "Validation Failed: 1: The number of interactions to retrieve must be positive;")]
#[case::a_page_before_the_first("GET", "/ID/messages?next_token=-1", json!(null), "Validation Failed: 1: The starting position must be nonnegative;")]
#[case::no_traces("GET", "/message/ID/traces?max_results=0", json!(null), "Validation Failed: 1: The number of traces to retrieve must be positive;")]
#[case::no_search("POST", "/_search", json!(null), "request body or source parameter is required")]
#[case::no_search_of_messages("POST", "/ID/_search", json!(null), "request body or source parameter is required")]
#[tokio::test]
async fn what_is_refused(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] expected: &str,
) {
    let id = begin(&app, json!({})).await;
    let request = format!("{method} {MEMORY}{}", path.replace("ID", &id));
    let body = Some(body).filter(|body| !body.is_null());
    let (status, answer) = app.call(&request, body).await;
    assert_eq!((status, reason(&answer)), (400, expected));
}

#[rstest]
#[case("GET", "/nope", None, "Memory [nope] not found")]
#[case("PUT", "/nope", Some(json!({"name": "x"})), "Memory [nope] not found")]
#[case("GET", "/nope/messages", None, "Memory [nope] not found")]
#[case("POST", "/nope/messages", Some(json!({"input": "x"})), "Memory [nope] not found")]
#[case("POST", "/nope/_search", Some(json!({})), "Memory [nope] not found")]
#[case("GET", "/message/nope", None, "Message [nope] not found")]
#[case("PUT", "/message/nope", Some(json!({"response": "x"})), "Message [nope] not found")]
#[case("GET", "/message/nope/traces", None, "Message [nope] not found")]
#[tokio::test]
async fn what_is_not_there(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<Value>,
    #[case] expected: &str,
) {
    let (status, answer) = app.call(&format!("{method} {MEMORY}{path}"), body).await;
    assert_eq!((status, reason(&answer)), (404, expected));
}

/// OpenSearch says it with a 500.
#[rstest]
#[tokio::test]
async fn a_cluster_can_go_without_conversations(#[future(awt)] app: App) {
    let off = json!({"persistent": {"plugins.ml_commons.memory_feature_enabled": false}});
    app.done("PUT /_cluster/settings", off).await;
    let (status, answer) = app.call(&format!("GET {MEMORY}"), None).await;
    let expected = "The Conversation Memory feature is not enabled. To enable, please update the setting plugins.ml_commons.memory_feature_enabled";
    assert_eq!((status, reason(&answer)), (403, expected));
}
