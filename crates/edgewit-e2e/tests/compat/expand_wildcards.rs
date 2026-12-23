//! Every state of `expand_wildcards` on the endpoints that take wildcards, as OpenSearch 3.10.1 answers (ADR 0207).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>

use std::collections::BTreeMap;

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{changing_cluster, delete_index_quietly, put_index, unique_name},
};

/// The indices of one test by the end of their names, and whether each is hidden and closed. `closed` and `hidden` have
/// the alias `via-<id>-<end>`.
const INDICES: [(&str, bool, bool); 4] = [
    ("open", false, false),
    ("closed", false, true),
    ("hidden", true, false),
    ("both", true, true),
];

const STATES: [&str; 12] = [
    "",
    "expand_wildcards=open",
    "expand_wildcards=closed",
    "expand_wildcards=hidden",
    "expand_wildcards=none",
    "expand_wildcards=all",
    "expand_wildcards=open,closed",
    "expand_wildcards=open,hidden",
    "expand_wildcards=closed,hidden",
    "expand_wildcards=none,open",
    "expand_wildcards=open,none",
    "expand_wildcards=",
];

async fn create() -> String {
    let id = unique_name("states");
    for (end, hidden, closed) in INDICES {
        let name = format!("{id}-{end}");
        let mut aliases = json!({});
        if hidden != closed {
            aliases[format!("via-{name}")] = json!({});
        }
        let body = json!({
            "settings": {"index.number_of_replicas": 0, "index.hidden": hidden},
            "mappings": {"properties": {"n": {"type": "integer"}}},
            "aliases": aliases,
        });
        assert_eq!(put_index(&name, Some(&body)).await.status(), 200, "{name}");
        if closed {
            ok("POST", &format!("/{name}/_close"), None).await;
        }
    }
    id
}

async fn delete(id: &str) {
    for (end, ..) in INDICES {
        delete_index_quietly(&format!("{id}-{end}")).await;
    }
}

/// The indices of the test `id` that `answer` names, or its number of shards, or why it was refused.
fn seen(id: &str, status: StatusCode, answer: &Value) -> Value {
    if let Some(reason) = answer["error"]["reason"].as_str() {
        return json!([status.as_u16(), reason.replace(id, "ID")]);
    }
    if let Some(shards) = answer["_shards"]["total"].as_u64()
        && answer.get("indices").is_none()
    {
        return json!([status.as_u16(), format!("{shards} shards")]);
    }
    let text = answer.to_string();
    let named = INDICES
        .iter()
        .map(|(end, ..)| *end)
        .filter(|end| text.contains(&format!("\"{id}-{end}\"")));
    json!([status.as_u16(), named.collect::<Vec<_>>().join(" ")])
}

#[rstest]
#[case::index("index", "GET", "/ID-*")]
#[case::mapping("mapping", "GET", "/ID-*/_mapping")]
#[case::field_mapping("field_mapping", "GET", "/ID-*/_mapping/field/n")]
#[case::settings("settings", "GET", "/ID-*/_settings")]
#[case::alias("alias", "GET", "/ID-*/_alias")]
#[case::field_caps("field_caps", "GET", "/ID-*/_field_caps?fields=n")]
#[case::stats("stats", "GET", "/ID-*/_stats")]
#[case::search("search", "GET", "/ID-*/_search")]
#[case::count("count", "GET", "/ID-*/_count")]
#[case::flush("flush", "POST", "/ID-*/_flush")]
#[case::cat("cat", "GET", "/_cat/indices/ID-*?format=json")]
#[case::resolve("resolve", "GET", "/_resolve/index/ID-*")]
#[case::state("state", "GET", "/_cluster/state/metadata/ID-*")]
#[case::health("health", "GET", "/_cluster/health/ID-*?level=indices")]
#[case::through_an_alias("through_an_alias", "GET", "/via-ID-*/_mapping")]
#[tokio::test]
async fn wildcards_reach(#[case] name: &str, #[case] method: &str, #[case] path: &str) {
    let id = create().await;
    let mut answers = BTreeMap::new();
    for state in STATES {
        let joint = if path.contains('?') { '&' } else { '?' };
        let path = format!("{path}{joint}{state}").replace("ID", &id);
        let (status, answer) = call(method, &path, None).await;
        answers.insert(state, seen(&id, status, &answer));
    }
    delete(&id).await;

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("wildcards_reach", answers);
    });
}

/// What each request does to the four indices, by the states it asks for.
#[rstest]
#[case::delete("delete", "DELETE", "/ID-*", None)]
#[case::close("close", "POST", "/ID-*/_close", None)]
#[case::open("open", "POST", "/ID-*/_open", None)]
#[case::put_mapping(
    "put_mapping",
    "PUT",
    "/ID-*/_mapping",
    Some(r#"{"properties":{"new":{"type":"long"}}}"#)
)]
#[case::put_settings(
    "put_settings",
    "PUT",
    "/ID-*/_settings",
    Some(r#"{"index.priority":7}"#)
)]
#[tokio::test]
async fn a_change_covers(
    #[case] name: &str,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let mut answers = BTreeMap::new();
    for state in &STATES[..8] {
        let id = create().await;
        let changing = changing_cluster().await;
        let sent = format!("{path}?{state}").replace("ID", &id);
        let (status, answer) = call(method, &sent, body).await;
        drop(changing);
        let refused = answer["error"]["reason"].as_str().unwrap_or_default();
        let mut after = vec![format!(
            "{} {}",
            status.as_u16(),
            refused.replace(&id, "ID")
        )];
        for (end, ..) in INDICES {
            after.push(format!(
                "{end}: {}",
                condition(&format!("{id}-{end}")).await
            ));
        }
        answers.insert(*state, after);
        delete(&id).await;
    }

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("a_change_covers", answers);
    });
}

/// Whether the index `name` is open, and which of the two changes it has.
async fn condition(name: &str) -> String {
    let (status, answer) = call("GET", &format!("/{name}"), None).await;
    if status == StatusCode::NOT_FOUND {
        return "gone".to_owned();
    }
    let path = format!("/_cat/indices/{name}?format=json&expand_wildcards=all");
    let mut out = ok("GET", &path, None).await[0]["status"]
        .as_str()
        .unwrap()
        .to_owned();
    if !answer[name]["mappings"]["properties"]["new"].is_null() {
        out.push_str(", new field");
    }
    if !answer[name]["settings"]["index"]["priority"].is_null() {
        out.push_str(", priority");
    }
    out
}

/// `*` and `_all` reach a hidden index through its alias only beside another name.
#[rstest]
#[case::star("/*/_mapping", false)]
#[case::all("/_all/_mapping", false)]
#[case::none("/_mapping", false)]
#[case::every_state("/_mapping?expand_wildcards=all", true)]
#[case::star_in_a_list("/ID-open,*/_mapping", true)]
#[tokio::test]
async fn every_index(#[case] path: &str, #[case] hidden: bool) {
    let id = create().await;
    let answer = ok("GET", &path.replace("ID", &id), None).await;
    delete(&id).await;

    assert!(answer.get(format!("{id}-open")).is_some(), "{path}");
    let shown = answer.get(format!("{id}-hidden")).is_some();
    assert_eq!(shown, hidden, "{path}");
}

/// A search that ignores unavailable indices leaves out a closed one that it names.
#[tokio::test]
async fn a_search_ignores_a_closed_index() {
    let id = create().await;
    let named = format!("/{id}-closed,{id}-open/_search");
    let refused = call("GET", &named, None).await;
    let ignored = ok("GET", &format!("{named}?ignore_unavailable=true"), None).await;
    let caps = format!("/{id}-closed/_field_caps?fields=n");
    let caps = ok("GET", &caps, None).await;
    delete(&id).await;

    assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);
    assert_eq!(ignored["_shards"]["total"], 1);
    assert_eq!(caps["indices"], json!([]));
}
