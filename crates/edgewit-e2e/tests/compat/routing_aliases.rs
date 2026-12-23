//! The routing of an alias: where documents written and read through it go, and which shards a search through it reads.
//! <https://docs.opensearch.org/3.10/im-plugin/index-alias/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of three shards with a document routed to each of `a`, `b` and `e`, which are on different shards, and the
/// aliases `<name>-<alias>` that `aliases` describes. A second index, `<name>2`, holds one document.
async fn filled(aliases: &Value) -> String {
    let name = unique_name("routing-aliases");
    let aliases: Value = aliases
        .as_object()
        .expect("aliases")
        .iter()
        .map(|(alias, body)| (format!("{name}-{alias}"), body.clone()))
        .collect();
    let settings = json!({"number_of_shards": 3, "number_of_replicas": 0});
    let body = json!({"settings": settings, "aliases": aliases});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    for routing in ["a", "b", "e"] {
        let path = format!("/{name}/_doc/{routing}?routing={routing}&refresh=true");
        put(&path, Some("{}")).await;
    }
    let other = format!("{name}2");
    let body = json!({"settings": settings});
    assert!(put_index(&other, Some(&body)).await.status().is_success());
    let path = format!("/{other}/_doc/other?routing=a&refresh=true");
    put(&path, Some("{}")).await;
    name
}

/// Writes the document at `path`, new or not.
async fn put(path: &str, body: Option<&str>) -> Value {
    let (status, answer) = call("PUT", path, body).await;
    assert!(status.is_success(), "PUT {path} -> {answer}");
    answer
}

async fn delete(name: &str) {
    delete_index_quietly(name).await;
    delete_index_quietly(&format!("{name}2")).await;
}

/// The aliases of the searches: `one` leads to `a`, `two` to `a` and `b`, `plain` anywhere.
fn searched() -> Value {
    json!({"one": {"routing": "a"}, "two": {"search_routing": "a,b"}, "plain": {}})
}

/// `NAME` in `expression` stands for the index; the second index is `NAME2`.
#[rstest]
#[case::one("NAME-one", "", json!(["a"]), 1)]
#[case::two("NAME-two", "", json!(["a", "b"]), 2)]
#[case::a_routing_picks_among_the_aliass("NAME-two", "&routing=b,e", json!(["b"]), 1)]
#[case::a_routing_the_alias_does_not_have("NAME-one", "&routing=b", json!(["a", "b", "e"]), 3)]
#[case::two_aliases("NAME-one,NAME-two", "", json!(["a", "b"]), 2)]
#[case::two_aliases_and_a_routing("NAME-one,NAME-two", "&routing=b", json!(["b"]), 1)]
#[case::the_index_too("NAME-one,NAME", "", json!(["a", "b", "e"]), 3)]
#[case::an_alias_without_routing_too("NAME-one,NAME-plain", "", json!(["a", "b", "e"]), 3)]
#[case::another_index_too("NAME-one,NAME2", "", json!(["a", "other"]), 4)]
#[case::a_pattern_follows_no_alias("NAME-o*", "", json!(["a", "b", "e"]), 3)]
#[case::an_alias_and_a_pattern("NAME-one,NAME-t*", "", json!(["a", "b", "e"]), 3)]
#[tokio::test]
async fn a_search_reads_the_shards_of_its_aliases(
    #[case] expression: &str,
    #[case] parameters: &str,
    #[case] ids: Value,
    #[case] shards: u64,
) {
    let name = filled(&searched()).await;
    let expression = expression.replace("NAME", &name);
    let path = format!("/{expression}/_search?size=99{parameters}");
    let found = ok("GET", &path, None).await;
    let parameters = parameters.trim_start_matches('&');
    let path = format!("/{expression}/_count?{parameters}");
    let count = ok("GET", &path, None).await;
    let header = match parameters.strip_prefix("routing=") {
        Some(routing) => json!({"index": expression, "routing": routing}),
        None => json!({"index": expression}),
    };
    let lines = format!("{header}\n{{\"size\":0}}\n");
    let many = ok("POST", "/_msearch", Some(&lines)).await;
    delete(&name).await;
    let hits = found["hits"]["hits"].as_array().expect("hits").iter();
    let mut read: Vec<&str> = hits.filter_map(|hit| hit["_id"].as_str()).collect();
    read.sort_unstable();
    assert_eq!(json!(read), ids);
    assert_eq!(found["_shards"]["total"], shards, "{found}");
    assert_eq!(count["count"], read.len(), "{count}");
    assert_eq!(count["_shards"]["total"], shards, "{count}");
    let many = &many["responses"][0];
    assert_eq!(many["_shards"]["total"], shards, "{many}");
}

#[tokio::test]
async fn documents_take_the_routing_of_their_alias() {
    let name = filled(&json!({"one": {"index_routing": "e"}})).await;
    let alias = format!("{name}-one");
    let path = format!("/{alias}/_doc/1?refresh=true");
    let written = put(&path, Some(r#"{"n":1}"#)).await;
    let update = format!("/{alias}/_update/1");
    let updated = ok("POST", &update, Some(r#"{"doc":{"n":2}}"#)).await;
    let read = ok("GET", &format!("/{alias}/_doc/1"), None).await;
    let routed = ok("GET", &format!("/{name}/_doc/1?routing=e"), None).await;
    let docs = json!({"docs": [{"_index": alias, "_id": "1"}]}).to_string();
    let many = ok("POST", "/_mget", Some(&docs)).await;
    let bulk = [
        json!({"index": {"_index": alias, "_id": "2"}}),
        json!({"n": 3}),
        json!({"update": {"_index": alias, "_id": "2"}}),
        json!({"doc": {"n": 4}}),
        json!({"index": {"_index": alias, "_id": "3", "routing": "b"}}),
        json!({"n": 5}),
        json!({"delete": {"_index": alias, "_id": "1"}}),
    ];
    let bulk = bulk.map(|line| format!("{line}\n")).concat();
    let bulk = ok("POST", "/_bulk?refresh=true", Some(&bulk)).await;
    let second = ok("GET", &format!("/{name}/_doc/2?routing=e"), None).await;
    let copy = json!({"source": {"index": format!("{name}2")}, "dest": {"index": alias, "routing": "discard"}});
    let path = "/_reindex?refresh=true";
    let copied = ok("POST", path, Some(&copy.to_string())).await;
    let copy = ok("GET", &format!("/{name}/_doc/other?routing=e"), None).await;
    let gone = ok("DELETE", &format!("/{alias}/_doc/other"), None).await;
    delete(&name).await;

    assert_eq!(written["_index"], name, "{written}");
    assert_eq!(updated["result"], "updated", "{updated}");
    for found in [&read, &routed, &many["docs"][0]] {
        assert_eq!(found["_routing"], "e", "{found}");
        assert_eq!(found["_source"], json!({"n": 2}), "{found}");
    }
    let items = bulk["items"].as_array().expect("items").iter();
    let statuses: Vec<&Value> = items
        .filter_map(|item| item.as_object()?.values().next())
        .map(|item| &item["status"])
        .collect();
    assert_eq!(json!(statuses), json!([201, 200, 400, 200]), "{bulk}");
    assert_eq!(bulk["items"][2]["index"]["_index"], name, "{bulk}");
    assert_eq!(second["_routing"], "e", "{second}");
    assert_eq!(second["_source"], json!({"n": 4}), "{second}");
    assert_eq!(copied["created"], 1, "{copied}");
    assert_eq!(copy["_routing"], "e", "{copy}");
    assert_eq!(gone["result"], "deleted", "{gone}");
}

#[rstest]
#[case::index("PUT", "_doc/1", Some("{}"))]
#[case::create("PUT", "_create/1", Some("{}"))]
#[case::get("GET", "_doc/1", None)]
#[case::delete("DELETE", "_doc/1", None)]
#[case::update("POST", "_update/1", Some(r#"{"doc":{}}"#))]
#[tokio::test]
async fn another_routing_than_the_aliass_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let name = filled(&json!({"one": {"routing": "a"}})).await;
    let path = format!("/{name}-one/{path}?routing=b");
    let answer = refused(method, &path, body).await;
    delete(&name).await;
    let reason = format!(
        "Alias [{name}-one] has index routing associated with it [a], and was provided with routing value [b], \
         rejecting operation"
    );
    assert_eq!(
        answer,
        (400, "illegal_argument_exception".to_owned(), reason)
    );
}

/// OpenSearch's `_explain` knows the filter of an alias, but not its routing: the request gives it.
#[tokio::test]
async fn explain_leaves_the_routing_to_the_request() {
    let name = filled(&json!({"one": {"routing": "a"}})).await;
    let query = r#"{"query":{"match_all":{}}}"#;
    let explain = async |id: &str, parameters: &str| {
        let path = format!("/{name}-one/_explain/{id}{parameters}");
        call("POST", &path, Some(query)).await.0.as_u16()
    };
    // Its id alone leads to another shard than its routing.
    let path = format!("/{name}/_doc/d1?routing=a&refresh=true");
    put(&path, Some("{}")).await;
    let without = explain("d1", "").await;
    let with = explain("d1", "?routing=a").await;
    let another = explain("b", "?routing=b").await;
    delete(&name).await;
    assert_eq!([without, with, another], [404, 200, 200]);
}

#[rstest]
#[case::routing(json!({"routing": "a"}), json!({"index_routing": "a", "search_routing": "a"}), "a a")]
#[case::index_routing(json!({"index_routing": "a"}), json!({"index_routing": "a"}), "a -")]
#[case::search_routing(json!({"search_routing": "a,b"}), json!({"search_routing": "a,b"}), "- a,b")]
#[case::the_specific_wins(
    json!({"index_routing": "i", "routing": "r"}),
    json!({"index_routing": "i", "search_routing": "r"}),
    "i r"
)]
#[case::with_a_filter(
    json!({"filter": {"term": {"n": 1}}, "routing": "a"}),
    json!({"filter": {"term": {"n": 1}}, "index_routing": "a", "search_routing": "a"}),
    "a a"
)]
#[tokio::test]
async fn an_alias_shows_its_routing(
    #[case] body: Value,
    #[case] shown: Value,
    #[case] in_cat: &str,
) {
    let name = filled(&json!({"created": body})).await;
    let alias = |kind: &str| format!("{name}-{kind}");
    let put = format!("/{name}/_alias/{}", alias("put"));
    ok("PUT", &put, Some(&body.to_string())).await;
    let mut add = body.clone();
    add["index"] = json!(name);
    add["alias"] = json!(alias("added"));
    let actions = json!({"actions": [{"add": add}]}).to_string();
    ok("POST", "/_aliases", Some(&actions)).await;
    let aliases = ok("GET", &format!("/{name}/_alias"), None).await;
    let path = format!(
        "/_cat/aliases/{}?h=routing.index,routing.search&format=json",
        alias("put")
    );
    let row = ok("GET", &path, None).await;
    delete(&name).await;
    let expected = json!({alias("created"): shown, alias("put"): shown, alias("added"): shown});
    assert_eq!(aliases[&name]["aliases"], expected);
    let row = [&row[0]["routing.index"], &row[0]["routing.search"]];
    assert_eq!(
        row.map(|cell| cell.as_str().unwrap_or("?")).join(" "),
        in_cat
    );
}

#[rstest]
#[case::routing("routing")]
#[case::index_routing("index_routing")]
#[tokio::test]
async fn an_alias_has_one_index_routing(#[case] key: &str) {
    let name = filled(&json!({})).await;
    let path = format!("/{name}/_alias/{name}-x");
    let answer = refused("PUT", &path, Some(&json!({key: "a,b"}).to_string())).await;
    delete(&name).await;
    let reason = format!("alias [{name}-x] has several index routing values associated with it");
    assert_eq!(
        answer,
        (400, "illegal_argument_exception".to_owned(), reason)
    );
}

/// A template shows its alias as an index made from it does, and that index follows it.
#[tokio::test]
async fn a_template_gives_its_index_a_routed_alias() {
    let name = unique_name("routing-aliases-template");
    let template = format!("/_index_template/{name}");
    let body = json!({
        "index_patterns": [format!("{name}-*")],
        "template": {"aliases": {format!("{name}.alias"): {"routing": "a"}}},
    });
    ok("PUT", &template, Some(&body.to_string())).await;
    let shown = ok("GET", &template, None).await;
    let index = format!("{name}-1");
    put(&format!("/{index}/_doc/1?refresh=true"), Some("{}")).await;
    let path = format!("/{name}.alias/_doc/2");
    put(&path, Some("{}")).await;
    let read = ok("GET", &format!("/{index}/_doc/2?routing=a"), None).await;
    delete_index_quietly(&index).await;
    call("DELETE", &template, None).await;
    let shown = &shown["index_templates"][0]["index_template"]["template"]["aliases"];
    let routed = json!({"index_routing": "a", "search_routing": "a"});
    assert_eq!(shown[format!("{name}.alias")], routed, "{shown}");
    assert_eq!(read["_routing"], "a", "{read}");
}
