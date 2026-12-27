//! Exclusions in the names of a request, `logs-*,-logs-old`, as OpenSearch 3.10.1 reads them (ADR 0360).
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

/// The indices of one test by the end of their names. `c` is closed and `h` hidden. `a` has the alias `ID-via`, `b` the
/// alias `other-ID` with a filter for one of its two documents.
const INDICES: [&str; 5] = ["a", "ab", "b", "c", "h"];

/// The expressions that every endpoint is asked for.
const EXPRESSIONS: [&str; 24] = [
    "ID-*,-ID-ab",
    "ID-*,-ID-a*",
    "ID-*,-ID-a*,ID-ab",
    "ID-*,-ID-via",
    "ID-a,ID-*,-ID-a",
    "ID-via,ID-*,-ID-a*",
    "-ID-a",
    "ID-a,-ID-a",
    "ID-*,-ID-none",
    "ID-*,-ID-none*",
    "none-ID-*,-ID-a",
    "ID-*,-ID-*",
    "ID-*,-ID-c",
    "ID-*,-ID-h",
    "ID-*,-ID-s",
    "ID-*,-ID-s*",
    "other-ID,ID-*,-ID-b",
    "other-ID*,-ID-b",
    "other-ID*,-other-ID",
    "ID-*,-other-ID*",
    "ID-*,-_x",
    "ID-*,--ID-a",
    "ID-*,-",
    "ID-none,ID-*,-ID-a",
];

async fn create() -> String {
    let id = unique_name("less");
    let template = json!({
        "index_patterns": [format!("{id}-s")],
        "data_stream": {},
        "priority": 500,
        "template": {"settings": {"number_of_replicas": 0}},
    });
    let path = format!("/_index_template/{id}");
    ok("PUT", &path, Some(&template.to_string())).await;
    ok("PUT", &format!("/_data_stream/{id}-s"), None).await;
    for end in INDICES {
        let name = format!("{id}-{end}");
        let aliases = match end {
            "a" => json!({format!("{id}-via"): {}}),
            "b" => json!({format!("other-{id}"): {"filter": {"term": {"n": 1}}}}),
            _ => json!({}),
        };
        let body = json!({
            "settings": {
                "number_of_shards": 1, "number_of_replicas": 0, "index.hidden": end == "h",
            },
            "mappings": {"properties": {"n": {"type": "integer"}}},
            "aliases": aliases,
        });
        assert_eq!(put_index(&name, Some(&body)).await.status(), 200, "{name}");
        for n in 1..=2 {
            let path = format!("/{name}/_doc/{n}?refresh=true");
            let (status, answer) = call("PUT", &path, Some(&json!({"n": n}).to_string())).await;
            assert_eq!(status, StatusCode::CREATED, "{answer}");
        }
    }
    ok("POST", &format!("/{id}-c/_close"), None).await;
    id
}

async fn delete(id: &str) {
    for end in INDICES {
        delete_index_quietly(&format!("{id}-{end}")).await;
    }
    call("DELETE", &format!("/_data_stream/{id}-s"), None).await;
    ok("DELETE", &format!("/_index_template/{id}"), None).await;
}

/// The indices, aliases and data streams of the test `id` that `answer` names, with its number of hits, or why it was
/// refused.
fn seen(id: &str, status: StatusCode, answer: &Value) -> String {
    let status = status.as_u16();
    if let Some(reason) = answer["error"]["reason"].as_str() {
        return format!("{status} {}", reason.replace(id, "ID"));
    }
    let text = answer.to_string();
    let mut names: Vec<String> = INDICES.iter().map(|end| format!("{id}-{end}")).collect();
    names.push(format!(".ds-{id}-s-000001"));
    names.push(format!("{id}-s"));
    names.push(format!("{id}-via"));
    names.push(format!("other-{id}"));
    names.retain(|name| text.contains(&format!("\"{name}\"")));
    let mut seen = format!("{status} {}", names.join(" ").replace(id, "ID"));
    if let Some(total) = answer["hits"]["total"]["value"].as_u64() {
        seen = format!("{seen}, {total} hits");
    } else if let Some(count) = answer["count"].as_u64() {
        seen = format!("{status} {count} documents");
    } else if let (Some(shards), None) =
        (answer["_shards"]["total"].as_u64(), answer.get("indices"))
    {
        seen = format!("{status} {shards} shards");
    }
    seen.trim_end().to_owned()
}

#[rstest]
#[case::search("search", "GET", "/EXPR/_search")]
#[case::ignoring("ignoring", "GET", "/EXPR/_count?ignore_unavailable=true")]
#[case::needing("needing", "GET", "/EXPR/_count?allow_no_indices=false")]
#[case::index("index", "GET", "/EXPR")]
#[case::every_state("every_state", "GET", "/EXPR/_mapping?expand_wildcards=all")]
#[case::open("open", "GET", "/EXPR/_settings?expand_wildcards=open")]
#[case::alias("alias", "GET", "/EXPR/_alias")]
#[case::shards("shards", "GET", "/EXPR/_search_shards")]
#[case::stats("stats", "GET", "/EXPR/_stats")]
#[case::field_caps("field_caps", "GET", "/EXPR/_field_caps?fields=n")]
#[case::refresh("refresh", "POST", "/EXPR/_refresh")]
#[case::cat("cat", "GET", "/_cat/indices/EXPR?format=json")]
#[case::resolve("resolve", "GET", "/_resolve/index/EXPR")]
#[case::state(
    "state",
    "GET",
    "/_cluster/state/metadata/EXPR?filter_path=metadata.indices"
)]
#[tokio::test]
async fn an_exclusion_leaves(#[case] name: &str, #[case] method: &str, #[case] path: &str) {
    let id = create().await;
    let mut answers = BTreeMap::new();
    for expression in EXPRESSIONS {
        // Edgewit knows aliases of data streams, OpenSearch does not and refuses the name (ADR 0159).
        if name == "alias" && expression.ends_with("-ID-s") {
            continue;
        }
        let path = path.replace("EXPR", expression).replace("ID", &id);
        let (status, answer) = call(method, &path, None).await;
        answers.insert(expression, seen(&id, status, &answer));
    }
    delete(&id).await;

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("an_exclusion_leaves", answers);
    });
}

/// The names of a header of `_msearch`, a list or a text.
#[rstest]
#[case::list(json!(["ID-*", "-ID-a*"]), 2)]
#[case::text(json!("ID-*,-ID-a*"), 2)]
#[tokio::test]
async fn a_search_among_many(#[case] index: Value, #[case] hits: u64) {
    let id = create().await;
    let header = json!({"index": index}).to_string().replace("ID", &id);
    let answer = ok("POST", "/_msearch", Some(&format!("{header}\n{{}}\n"))).await;
    delete(&id).await;

    let total = &answer["responses"][0]["hits"]["total"]["value"];
    assert_eq!(total, hits, "{answer}");
}

/// The names of aliases, where `-` excludes also before a wildcard.
#[tokio::test]
async fn alias_names() {
    let id = create().await;
    let mut answers = BTreeMap::new();
    for names in [
        "ID-*,-ID-via",
        "*ID*,-other-*",
        "*ID*,-ID-none",
        "-ID-via",
        "ID-via,-ID-via",
        "ID-via,-ID-*",
        "other-ID,ID-*,-ID-via",
        "other-ID,ID-*,-other-ID",
        "ID-none,ID-*,-ID-none",
        "*ID*,-*",
        "ID-none*",
    ] {
        for (method, path) in [
            ("GET", "/_alias/NAMES"),
            ("HEAD", "/_alias/NAMES"),
            ("GET", "/ID-*/_alias/NAMES"),
            ("GET", "/_cat/aliases/NAMES?format=json"),
        ] {
            let sent = path.replace("NAMES", names).replace("ID", &id);
            let (status, answer) = call(method, &sent, None).await;
            let mut seen = seen(&id, status, &answer);
            if let Some(error) = answer["error"].as_str() {
                seen = format!("{seen}: {}", error.replace(&id, "ID"));
            }
            answers.insert(format!("{names} {method} {path}"), seen);
        }
    }
    delete(&id).await;

    assert_json_snapshot!(answers);
}

/// What a request does to the indices, the data stream and the aliases.
#[rstest]
#[case::delete("delete", "DELETE", "/ID-*,-ID-a*", None)]
#[case::delete_by_a_missing_name("delete_by_a_missing_name", "DELETE", "/ID-*,-ID-none", None)]
#[case::delete_but_an_alias("delete_but_an_alias", "DELETE", "/ID-*,-ID-via", None)]
#[case::delete_nothing("delete_nothing", "DELETE", "/ID-*,-ID-*", None)]
#[case::close("close", "POST", "/ID-*,-ID-ab/_close", None)]
#[case::put_mapping(
    "put_mapping",
    "PUT",
    "/ID-*,-ID-a/_mapping",
    Some(r#"{"properties": {"new": {"type": "long"}}}"#)
)]
#[case::put_settings(
    "put_settings",
    "PUT",
    "/ID-*,-ID-a*/_settings",
    Some(r#"{"index.priority": 7}"#)
)]
#[case::put_alias("put_alias", "PUT", "/ID-*,-ID-ab/_alias/new-ID", None)]
#[case::add_alias(
    "add_alias",
    "POST",
    "/_aliases",
    Some(r#"{"actions": [{"add": {"indices": ["ID-*", "-ID-ab"], "alias": "new-ID"}}]}"#)
)]
#[case::add_alias_but_to_a_missing_index(
    "add_alias_but_to_a_missing_index",
    "POST",
    "/_aliases",
    Some(r#"{"actions": [{"add": {"indices": ["ID-*", "-ID-none"], "alias": "new-ID"}}]}"#)
)]
#[case::add_alias_but_to_nothing(
    "add_alias_but_to_nothing",
    "POST",
    "/_aliases",
    Some(r#"{"actions": [{"add": {"indices": ["ID-*", "-ID-none*"], "alias": "new-ID"}}]}"#)
)]
#[case::remove_aliases(
    "remove_aliases",
    "POST",
    "/_aliases",
    Some(r#"{"actions": [{"remove": {"index": "ID-*", "aliases": ["*ID*", "-ID-via"]}}]}"#)
)]
#[case::delete_aliases("delete_aliases", "DELETE", "/ID-*,-ID-a/_alias/*ID*", None)]
#[tokio::test]
async fn a_change_spares(
    #[case] name: &str,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let id = create().await;
    let changing = changing_cluster().await;
    let body = body.map(|body| body.replace("ID", &id));
    let (status, answer) = call(method, &path.replace("ID", &id), body.as_deref()).await;
    drop(changing);
    let refused = answer["error"]["reason"].as_str().unwrap_or_default();
    let mut after = vec![format!(
        "{} {}",
        status.as_u16(),
        refused.replace(&id, "ID")
    )];
    for end in INDICES {
        let now = condition(&format!("{id}-{end}")).await;
        after.push(format!("{end}: {now}").replace(&id, "ID"));
    }
    let (stream, _) = call("GET", &format!("/_data_stream/{id}-s"), None).await;
    after.push(format!("s: {}", stream.as_u16()));
    delete(&id).await;

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("a_change_spares", after);
    });
}

/// Whether the index `name` is open, its aliases, and which of the changes it has.
async fn condition(name: &str) -> String {
    let (status, answer) = call("GET", &format!("/{name}"), None).await;
    if status == StatusCode::NOT_FOUND {
        return "gone".to_owned();
    }
    let path = format!("/_cat/indices/{name}?format=json&expand_wildcards=all");
    let listed = ok("GET", &path, None).await;
    let index = &answer[name];
    let aliases: Vec<&String> = index["aliases"].as_object().unwrap().keys().collect();
    json!([
        listed[0]["status"],
        aliases,
        index["mappings"]["properties"]["new"]["type"],
        index["settings"]["index"]["priority"],
    ])
    .to_string()
}
