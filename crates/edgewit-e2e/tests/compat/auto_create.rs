//! A write to an index that does not exist creates it, as `action.auto_create_index` allows.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    cluster_settings,
    index::{delete_index_quietly, get_index, unique_name},
};

const SETTING: &str = "action.auto_create_index";

/// What the settings of an index say, without what differs from index to index.
fn comparable(mut index: Value) -> Value {
    let settings = index["settings"]["index"].as_object_mut().unwrap();
    for own in ["uuid", "creation_date", "provided_name", "version"] {
        settings.remove(own);
    }
    index
}

async fn exists(name: &str) -> bool {
    call("GET", &format!("/{name}"), None).await.0 == StatusCode::OK
}

fn missing(name: &str) -> Value {
    json!({
        "type": "index_not_found_exception", "reason": format!("no such index [{name}]"), "index": name,
        "resource.id": name, "resource.type": "index_expression", "index_uuid": "_na_",
    })
}

fn forbidden(name: &str, why: &str) -> Value {
    json!({
        "type": "index_not_found_exception",
        "reason": format!("no such index [{name}] and [action.auto_create_index] {why}"),
        "index": name, "index_uuid": "_na_",
    })
}

fn body(error: &Value, status: u16) -> Value {
    let mut root = error.clone();
    root["root_cause"] = json!([error]);
    json!({"error": root, "status": status})
}

#[rstest]
#[case::put("PUT", "_doc/1", r#"{"a":"x","n":1}"#)]
#[case::post("POST", "_doc/1", r#"{"a":"x","n":1}"#)]
#[case::generated_id("POST", "_doc", r#"{"a":"x","n":1}"#)]
#[case::create("PUT", "_create/1", r#"{"a":"x","n":1}"#)]
#[case::upsert("POST", "_update/1", r#"{"doc":{"a":"x","n":1},"doc_as_upsert":true}"#)]
#[tokio::test]
async fn the_first_write_creates_the_index(
    #[case] method: &str,
    #[case] route: &str,
    #[case] doc: &str,
) {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-create");

    let (status, answer) = call(method, &format!("/{name}/{route}?refresh=true"), Some(doc)).await;
    let index = get_index(&name).await;
    let count = ok("GET", &format!("/{name}/_count"), None).await["count"].clone();
    delete_index_quietly(&name).await;

    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert_eq!(answer["_shards"]["total"], 2);
    assert_eq!(count, 1);
    let text =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});
    assert_eq!(
        comparable(index),
        json!({
            "aliases": {},
            "mappings": {"properties": {"a": text, "n": {"type": "long"}}},
            "settings": {"index": {
                "number_of_shards": "1", "number_of_replicas": "1", "replication": {"type": "DOCUMENT"},
            }},
        })
    );
}

#[tokio::test]
async fn the_matching_template_applies_with_its_default_pipeline() {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-template");
    let template = json!({
        "index_patterns": [format!("{name}*")], "priority": 900,
        "template": {
            "settings": {"number_of_shards": 2, "number_of_replicas": 0, "default_pipeline": name},
            "mappings": {"properties": {"a": {"type": "keyword"}}},
            "aliases": {format!("{name}-alias"): {}},
        },
    });
    let pipeline = json!({"processors": [{"set": {"field": "stage", "value": 1}}]});
    let (template_path, pipeline_path) = (
        format!("/_index_template/{name}"),
        format!("/_ingest/pipeline/{name}"),
    );
    ok("PUT", &pipeline_path, Some(&pipeline.to_string())).await;
    ok("PUT", &template_path, Some(&template.to_string())).await;

    let single = format!("{name}-1");
    call("PUT", &format!("/{single}/_doc/1"), Some(r#"{"a":"x"}"#)).await;
    let bulked = format!("{name}-2");
    let lines = format!(
        "{}\n{{\"a\":\"x\"}}\n",
        json!({"index": {"_index": bulked, "_id": "1"}})
    );
    ok("POST", "/_bulk", Some(&lines)).await;
    let mut found = Vec::new();
    for index in [&single, &bulked] {
        let doc = ok("GET", &format!("/{index}/_doc/1"), None).await;
        found.push((comparable(get_index(index).await), doc["_source"].clone()));
        delete_index_quietly(index).await;
    }
    ok("DELETE", &template_path, None).await;
    ok("DELETE", &pipeline_path, None).await;

    let index = json!({
        "aliases": {format!("{name}-alias"): {}},
        "mappings": {"properties": {"a": {"type": "keyword"}, "stage": {"type": "long"}}},
        "settings": {"index": {
            "number_of_shards": "2", "number_of_replicas": "0", "default_pipeline": name,
            "replication": {"type": "DOCUMENT"},
        }},
    });
    let expected = (index, json!({"a": "x", "stage": 1}));
    assert_eq!(found, [expected.clone(), expected]);
}

/// OpenSearch creates the index before it reads the document, so a refused document leaves an empty index.
#[rstest]
#[case::update_without_upsert("POST", "_update/1", r#"{"doc":{"a":1}}"#, 404, true)]
#[case::bad_document("PUT", "_doc/1", "[1]", 400, true)]
#[case::missing_pipeline("PUT", "_doc/1?pipeline=no-such-pipeline", r#"{"a":1}"#, 400, false)]
#[case::half_a_condition("PUT", "_doc/1?if_seq_no=1", r#"{"a":1}"#, 400, false)]
#[case::condition("PUT", "_doc/1?if_seq_no=1&if_primary_term=1", r#"{"a":1}"#, 409, true)]
#[tokio::test]
async fn a_refused_write_may_still_create_the_index(
    #[case] method: &str,
    #[case] route: &str,
    #[case] doc: &str,
    #[case] status: u16,
    #[case] created: bool,
) {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-refused");

    let answer = call(method, &format!("/{name}/{route}"), Some(doc)).await;
    let there = exists(&name).await;
    delete_index_quietly(&name).await;

    assert_eq!(answer.0, status, "{}", answer.1);
    assert_eq!(there, created);
}

#[tokio::test]
async fn a_delete_never_creates_an_index() {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-delete");
    let lines = format!("{}\n", json!({"delete": {"_index": name, "_id": "1"}}));

    let single = call("DELETE", &format!("/{name}/_doc/1"), None).await;
    let bulk = ok("POST", "/_bulk", Some(&lines)).await;

    assert_eq!(single, (StatusCode::NOT_FOUND, body(&missing(&name), 404)));
    let item = &bulk["items"][0]["delete"];
    assert_eq!(
        (&item["status"], &item["error"]),
        (&json!(404), &missing(&name))
    );
    assert!(!exists(&name).await);
}

#[rstest]
#[case::upper_case("AUTO", "must be lowercase")]
#[case::plus("+auto", "must not start with '_', '-', or '+'")]
#[tokio::test]
async fn a_name_no_index_can_have_is_refused(#[case] name: &str, #[case] why: &str) {
    let _settings = cluster_settings::lock().await;
    let answer = call("PUT", &format!("/{name}/_doc/1"), Some(r#"{"a":1}"#)).await;

    let error = json!({
        "type": "invalid_index_name_exception", "reason": format!("Invalid index name [{name}], {why}"),
        "index": name, "index_uuid": "_na_",
    });
    assert_eq!(answer, (StatusCode::BAD_REQUEST, body(&error, 400)));
}

/// `{}` in a value stands for a name the test makes.
#[rstest]
#[case::on("true", None)]
#[case::empty("", None)]
#[case::allowed("+{}*,-*", None)]
#[case::first_match_wins("+{}*,-{}*", None)]
#[case::plain_name("other, {}", None)]
#[case::excluded(
    "-{}*,+*",
    Some("contains [-{}*] which forbids automatic creation of the index")
)]
#[case::not_named("other-*,-another", Some("([other-*,-another]) doesn't match"))]
#[tokio::test]
async fn the_setting_says_which_indices_a_write_creates(
    #[case] setting: &str,
    #[case] refused: Option<&str>,
) {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-policy");
    cluster_settings::set(SETTING, &json!(setting.replace("{}", &name))).await;

    let mut answers = Vec::new();
    for (method, route, doc) in [
        ("PUT", "_doc/1", r#"{"a":1}"#),
        ("PUT", "_create/2", r#"{"a":1}"#),
        ("POST", "_doc", r#"{"a":1}"#),
        (
            "POST",
            "_update/3",
            r#"{"doc":{"a":1},"doc_as_upsert":true}"#,
        ),
    ] {
        answers.push(call(method, &format!("/{name}/{route}"), Some(doc)).await);
    }
    cluster_settings::set(SETTING, &Value::Null).await;
    let created = exists(&name).await;
    delete_index_quietly(&name).await;

    assert_eq!(created, refused.is_none());
    for answer in answers {
        match refused {
            None => assert_eq!(answer.0, StatusCode::CREATED, "{}", answer.1),
            Some(why) => {
                let error = forbidden(&name, &why.replace("{}", &name));
                assert_eq!(answer, (StatusCode::NOT_FOUND, body(&error, 404)));
            }
        }
    }
}

#[tokio::test]
async fn false_creates_none_and_only_an_update_says_why() {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-off");
    let lines = format!("{}\n{{}}\n", json!({"index": {"_index": name, "_id": "1"}}));
    cluster_settings::set(SETTING, &json!(false)).await;

    let single = call("PUT", &format!("/{name}/_doc/1"), Some(r#"{"a":1}"#)).await;
    let update = call("POST", &format!("/{name}/_update/1"), Some(r#"{"doc":{}}"#)).await;
    let bulk = ok("POST", "/_bulk", Some(&lines)).await;
    cluster_settings::set(SETTING, &Value::Null).await;

    let update_refused = forbidden(&name, "is [false]");
    assert_eq!(single, (StatusCode::NOT_FOUND, body(&missing(&name), 404)));
    assert_eq!(update, (StatusCode::NOT_FOUND, body(&update_refused, 404)));
    let item = &bulk["items"][0]["index"];
    assert_eq!(
        (&item["status"], &item["error"]),
        (&json!(404), &missing(&name))
    );
    assert!(!exists(&name).await);
}

#[tokio::test]
async fn a_bulk_creates_what_it_may_and_refuses_the_rest_item_by_item() {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-bulk");
    let (yes, no) = (format!("{name}-yes"), format!("{name}-no"));
    let action =
        |action: &str, index: &str, id: &str| json!({action: {"_index": index, "_id": id}});
    let lines = [
        action("index", &yes, "1"),
        json!({"a": 1}),
        action("index", &no, "1"),
        json!({"a": 1}),
        action("update", &no, "2"),
        json!({"doc": {"a": 1}, "doc_as_upsert": true}),
        action("create", &yes, "2"),
        json!({"a": 2}),
        action("delete", &no, "3"),
    ]
    .iter()
    .fold(String::new(), |lines, line| format!("{lines}{line}\n"));
    cluster_settings::set(SETTING, &json!(format!("-{name}-no*,+*"))).await;

    let answer = ok("POST", "/_bulk", Some(&lines)).await;
    cluster_settings::set(SETTING, &Value::Null).await;
    let there = (exists(&yes).await, exists(&no).await);
    delete_index_quietly(&yes).await;

    let refused = forbidden(
        &no,
        &format!("contains [-{name}-no*] which forbids automatic creation of the index"),
    );
    let expected = [
        (201, Value::Null),
        (404, refused.clone()),
        (404, refused.clone()),
        (201, Value::Null),
        // Alone, a delete says only that the index is missing.
        (404, refused),
    ];
    let items = answer["items"].as_array().unwrap();
    assert_eq!(items.len(), expected.len(), "{answer}");
    for (item, (status, error)) in items.iter().zip(&expected) {
        let result = item.as_object().unwrap().values().next().unwrap();
        assert_eq!(
            (&result["status"], &result["error"]),
            (&json!(status), error)
        );
    }
    assert_eq!(there, (true, false));
}

#[rstest]
#[case::plus(
    "+",
    "[+] for setting [action.auto_create_index] must contain an index name after [+]"
)]
#[case::minus(
    "a,-",
    "[a,-] for setting [action.auto_create_index] must contain an index name after [-]"
)]
#[case::empty_part(
    "a,,",
    "[a,,] for setting [action.auto_create_index] must be either [true, false, or a comma separated list of index \
     patterns]"
)]
#[tokio::test]
async fn a_list_that_does_not_parse_is_refused(#[case] value: &str, #[case] reason: &str) {
    let _settings = cluster_settings::lock().await;
    let set = json!({"persistent": {SETTING: value}}).to_string();
    let (status, answer) = call("PUT", "/_cluster/settings", Some(&set)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    assert_eq!(answer["error"]["reason"], format!("Can't parse {reason}"));
}

#[tokio::test]
async fn parallel_first_writes_create_one_index_and_lose_nothing() {
    let _settings = cluster_settings::lock().await;
    let name = unique_name("auto-race");
    let mut writes = tokio::task::JoinSet::new();
    for n in 0..20 {
        let path = format!("/{name}/_doc/{n}");
        writes.spawn(async move { call("PUT", &path, Some(r#"{"a":1}"#)).await.0 });
    }

    let statuses = writes.join_all().await;
    ok("POST", &format!("/{name}/_refresh"), None).await;
    let count = ok("GET", &format!("/{name}/_count"), None).await["count"].clone();
    delete_index_quietly(&name).await;

    assert!(
        statuses.iter().all(|status| *status == StatusCode::CREATED),
        "{statuses:?}"
    );
    assert_eq!(count, 20);
}
