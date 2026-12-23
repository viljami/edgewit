//! Legacy index templates, `/_template`, as OpenSearch 3.10.1 answers them (ADR 0200).
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>
//!
//! Names share one namespace on the server, so each test has its own prefix, written `P` in its requests and in the
//! snapshots. Templates for every index, `*`, are in the tests of `edgewit-core`: here they would reach other tests.

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, unique_name},
    shapes::refusal,
};

/// What only one server names, or that tells nothing of a template.
const SHOWN: &str = "filter_path=*.aliases,*.mappings,*.settings.index.number_of_replicas,*.settings.index.refresh_interval";

/// The answer to a request: an error in a line, or the status and the body.
async fn answer(prefix: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let path = path.replace('P', prefix).replace("SHOWN", SHOWN);
    let body = body.map(|body| body.to_string().replace('P', prefix));
    let (status, answer) = call(method, &path, body.as_deref()).await;
    let shown = if answer["error"].is_null() {
        json!([status.as_u16(), answer])
    } else {
        json!(format!("{status} {}", refusal(&answer)))
    };
    serde_json::from_str(&shown.to_string().replace(prefix, "P")).unwrap()
}

/// The answers to `requests`, one after the other. Deletes the templates and the index `P-1` that they made.
async fn answers(requests: &[(&str, &str, Option<Value>)]) -> Vec<Value> {
    let prefix = unique_name("ltpl");
    let mut shown = Vec::new();
    for (method, path, body) in requests {
        let answer = answer(&prefix, method, path, body.as_ref()).await;
        shown.push(json!([format!("{method} {path}"), body, answer]));
    }
    delete_index_quietly(&format!("{prefix}-1")).await;
    for kind in ["_template", "_index_template"] {
        let _ = call("DELETE", &format!("/{kind}/{prefix}*"), None).await;
    }
    shown
}

fn full() -> Value {
    json!({
        "index_patterns": ["P-*"],
        "order": 1,
        "version": 3,
        "settings": {"number_of_replicas": 0, "index": {"refresh_interval": "5s"}},
        "mappings": {"properties": {"x": {"type": "keyword"}, "y": {"type": "long"}}, "_meta": {"a": [1, null]}},
        "aliases": {"P-all": {}, "{index}-q": {"filter": {"term": {"x": "1"}}, "routing": "1"}},
    })
}

#[tokio::test]
async fn a_template_is_kept_shown_and_deleted() {
    let shown = answers(&[
        ("GET", "/_template/P-a", None),
        ("HEAD", "/_template/P-a", None),
        ("PUT", "/_template/P-a", Some(full())),
        ("PUT", "/_template/P-a?create=true", Some(full())),
        ("POST", "/_template/P-b?order=7&cause=c", Some(json!({"index_patterns": "P-*"}))),
        ("GET", "/_template/P-a", None),
        ("GET", "/_template/P-a?flat_settings=true&filter_path=*.settings", None),
        ("GET", "/_template/P-*,zz?filter_path=*.order", None),
        ("HEAD", "/_template/P-a", None),
        ("GET", "/_cat/templates/P-*?h=name,index_patterns,order,version,composed_of&s=name&format=json", None),
        ("GET", "/_cluster/state/metadata?filter_path=metadata.templates.P-a", None),
        ("DELETE", "/_template/P-a,P-b", None),
        ("DELETE", "/_template/P-*", None),
        ("DELETE", "/_template/P-*", None),
        ("GET", "/_template/P-*", None),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn an_index_gets_every_template_that_matches() {
    let over = json!({
        "index_patterns": ["zz", "P-*"],
        "order": 2,
        "settings": {"number_of_replicas": 2},
        "mappings": {"properties": {"x": {"type": "text"}}},
    });
    let own = json!({
        "mappings": {"properties": {"y": {"type": "date"}, "z": {"type": "ip"}}},
        "settings": {"number_of_replicas": 1},
        "aliases": {"P-all": {"is_write_index": true}},
    });
    let shown = answers(&[
        ("PUT", "/_template/P-a", Some(full())),
        ("PUT", "/_template/P-b", Some(over)),
        ("PUT", "/P-1", None),
        ("GET", "/P-1?SHOWN", None),
        ("DELETE", "/P-1", None),
        ("PUT", "/P-1", Some(own)),
        ("GET", "/P-1?SHOWN", None),
        ("DELETE", "/P-1", None),
        (
            "PUT",
            "/P-1/_doc/1?refresh=true&filter_path=result",
            Some(json!({"x": "a", "new": 1})),
        ),
        ("GET", "/P-1?SHOWN", None),
    ])
    .await;
    assert_json_snapshot!(shown);
}

/// Lists are joined, those of named objects by name, and objects key by key.
#[tokio::test]
async fn mappings_are_joined() {
    let named = |name: &str, body: Value| json!({ name: body });
    let low = json!({"index_patterns": ["P-*"], "order": 1, "mappings": {
        "dynamic": "strict",
        "dynamic_date_formats": ["yyyy", "dd"],
        "dynamic_templates": [
            named("t0", json!({"match": "z*", "mapping": {"type": "keyword"}})),
            named("t1", json!({"match": "a*", "match_mapping_type": "string", "mapping": {"type": "keyword", "ignore_above": 5}})),
        ],
        "properties": {
            "y": {"type": "text", "analyzer": "simple"},
            "k": {"type": "keyword", "ignore_above": 3},
            "o": {"properties": {"x": {"type": "ip"}}},
        },
    }});
    let high = json!({"index_patterns": ["P-*"], "order": 2, "aliases": {"P-q": {"routing": "1"}}, "mappings": {
        "dynamic": true,
        "dynamic_date_formats": ["MM", "yyyy"],
        "dynamic_templates": [
            named("t2", json!({"match": "c*", "mapping": {"type": "long"}})),
            named("t1", json!({"match": "b*", "mapping": {"type": "keyword"}})),
        ],
        "properties": {"k": {"type": "keyword"}, "o": {"properties": {"z": {"type": "ip"}}}},
    }});
    let own = json!({
        "aliases": {"P-q": {"filter": {"term": {"y": "1"}}}},
        "mappings": {"dynamic_templates": [
            named("t3", json!({"match": "d*", "mapping": {"type": "long"}})),
            named("t0", json!({"match": "y*", "mapping": {"type": "long"}})),
        ]},
    });
    let shown = answers(&[
        ("PUT", "/_template/P-a", Some(low)),
        ("PUT", "/_template/P-b", Some(high)),
        ("PUT", "/P-1", Some(own)),
        ("GET", "/P-1?SHOWN", None),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_composable_template_takes_the_place_of_all() {
    let composable = json!({
        "index_patterns": ["P-1*"], "priority": 900, "template": {"mappings": {"properties": {"c": {"type": "ip"}}}},
    });
    let shown = answers(&[
        ("PUT", "/_template/P-a", Some(full())),
        ("PUT", "/_index_template/P-c", Some(composable)),
        ("PUT", "/P-1", None),
        ("GET", "/P-1?SHOWN", None),
        (
            "GET",
            "/_cat/templates/P-*?h=name,order,composed_of&s=name&format=json",
            None,
        ),
    ])
    .await;
    assert_json_snapshot!(shown);
}

#[rstest]
#[case::no_patterns(json!({}))]
#[case::empty_patterns(json!({"index_patterns": []}))]
#[case::patterns_no_text(json!({"index_patterns": 5}))]
#[case::unknown_key(json!({"index_patterns": ["P-*"], "foo": 1}))]
#[case::order(json!({"index_patterns": ["P-*"], "order": "a"}))]
#[case::order_not_whole(json!({"index_patterns": ["P-*"], "order": 1.7}))]
#[case::version(json!({"index_patterns": ["P-*"], "version": "3"}))]
#[case::version_not_whole(json!({"index_patterns": ["P-*"], "version": 1.5}))]
#[case::settings(json!({"index_patterns": ["P-*"], "settings": []}))]
#[case::typed_mappings(json!({"index_patterns": ["P-*"], "mappings": {"_doc": {"properties": {}}}}))]
#[case::unknown_type(json!({"index_patterns": ["P-*"], "mappings": {"properties": {"x": {"type": "kk"}}}}))]
#[case::unknown_analyzer(json!({"index_patterns": ["P-*"], "mappings": {"properties": {"x": {"type": "text", "analyzer": "nope"}}}}))]
#[case::unknown_setting(json!({"index_patterns": ["P-*"], "settings": {"foo": 1}}))]
#[case::bad_setting(json!({"index_patterns": ["P-*"], "settings": {"number_of_shards": 0}}))]
#[case::bad_analyzer(json!({"index_patterns": ["P-*"], "settings": {"analysis": {"analyzer": {"m": {"type": "custom", "tokenizer": "nope"}}}}}))]
#[case::pattern_with_an_underscore(json!({"index_patterns": ["_P*"]}))]
#[case::pattern_with_a_space(json!({"index_patterns": ["P x"]}))]
#[case::patterns_with_signs(json!({"index_patterns": ["P#b", "c,d"]}))]
#[case::alias_name(json!({"index_patterns": ["P-*"], "aliases": {"a b": {}}}))]
#[case::alias_like_a_pattern(json!({"index_patterns": ["P-*", "P-x"], "aliases": {"P-x": {}}}))]
#[case::alias_no_object(json!({"index_patterns": ["P-*"], "aliases": {"P-x": 5}}))]
#[case::hidden_everywhere(json!({"index_patterns": ["*"], "settings": {"hidden": true}}))]
#[tokio::test]
async fn a_bad_template_is_refused(#[case] body: Value) {
    let shown = answers(&[("PUT", "/_template/P-a", Some(body))]).await;
    let test = std::thread::current();
    let (_, name) = test.name().unwrap().rsplit_once("::case_").unwrap();
    insta::with_settings!({snapshot_suffix => name.trim_start_matches(|sign: char| !sign.is_ascii_lowercase())}, {
        assert_json_snapshot!(shown);
    });
}

#[tokio::test]
async fn names_and_parameters_are_checked() {
    let body = || Some(json!({"index_patterns": ["P-*"]}));
    let shown = answers(&[
        ("PUT", "/_template/P%20b", body()),
        ("PUT", "/_template/P%2Cb", body()),
        ("PUT", "/_template/P%23b", body()),
        ("PUT", "/_template/P*b", body()),
        ("PUT", "/_template/_P", body()),
        ("PUT", "/_template/P-B%20", body()),
        ("PUT", "/_template/P-a", None),
        ("PUT", "/_template/P-a?order=a", body()),
        ("PUT", "/_template/P-a?create=maybe", body()),
        ("PUT", "/_template/P-a?timeout=1s", body()),
        ("GET", "/_template/P-a?foo=1", None),
        ("GET", "/_template?foo=1", None),
        ("HEAD", "/_template/P-a?foo=1", None),
        ("DELETE", "/_template/P-a?timeout=1s", None),
        ("DELETE", "/_template/P-a", None),
    ])
    .await;
    assert_json_snapshot!(shown);
}

/// `template` is what `index_patterns` was called before 6.0.
#[tokio::test]
async fn orders_versions_and_patterns_are_read() {
    let get = ("GET", "/_template/P-a", None);
    let put = |body: Value| ("PUT", "/_template/P-a", Some(body));
    let shown = answers(&[
        put(json!({"index_patterns": ["P-*"], "order": "5"})),
        get.clone(),
        put(json!({"index_patterns": ["P-*"], "order": null})),
        get.clone(),
        put(json!({"index_patterns": ["P-*"], "order": -3, "version": -1})),
        get.clone(),
        ("PUT", "/_template/P-a?order=5", Some(json!({"index_patterns": ["P-*", 5], "order": 3}))),
        get.clone(),
        put(json!({"template": "P-x*"})),
        get.clone(),
        put(json!({"template": "P-x*", "index_patterns": ["P-y*"]})),
        get.clone(),
        put(json!({"index_patterns": ["P-*"], "aliases": {"P-q": {"is_write_index": true, "routing": "1"}}})),
        get,
    ])
    .await;
    assert_json_snapshot!(shown);
}
