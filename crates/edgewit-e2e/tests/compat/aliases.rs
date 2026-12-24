//! Index aliases, as OpenSearch 3.10.1 answers them: the alias APIs, and writes, reads and searches through an alias.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/alias/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-alias/>
//!
//! Alias names share one namespace on the server, so each test names its aliases after its unique prefix too.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const MAPPINGS: &str = r#"{"properties":{"x":{"type":"long"}}}"#;

async fn create(name: &str, aliases: Value) {
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": serde_json::from_str::<Value>(MAPPINGS).unwrap(),
        "aliases": aliases,
    });
    let response = put_index(name, Some(&body)).await;
    assert_eq!(response.status(), StatusCode::OK, "PUT /{name}");
}

#[tokio::test]
async fn aliases_route_writes_reads_and_searches() {
    let p = unique_name("alias-route");
    let (a, b, writes, only_ones) = (
        format!("{p}-a"),
        format!("{p}-b"),
        format!("{p}-w"),
        format!("{p}-f"),
    );
    create(
        &a,
        json!({&writes: {"is_write_index": true}, &only_ones: {"filter": {"term": {"x": 1}}}}),
    )
    .await;
    create(&b, json!({&writes: {}, &only_ones: {}})).await;

    let (status, written) = call(
        "PUT",
        &format!("/{writes}/_doc/1?refresh=true"),
        Some(r#"{"x":1}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    let (status, body) = call(
        "PUT",
        &format!("/{a}/_doc/3?refresh=true"),
        Some(r#"{"x":3}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = call(
        "PUT",
        &format!("/{b}/_doc/2?refresh=true"),
        Some(r#"{"x":2}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (code, kind, reason) = refused("GET", &format!("/{writes}/_doc/1"), None).await;
    let searched = ok(
        "POST",
        &format!("/{only_ones}/_search"),
        Some(r#"{"sort":[{"x":"asc"}]}"#),
    )
    .await;
    let counted = ok("GET", &format!("/{only_ones},{a}/_count"), None).await;
    let refreshed = ok("POST", &format!("/{writes}/_refresh"), None).await;
    let mapping = ok("GET", &format!("/{writes}/_mapping"), None).await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    assert_eq!(written["_index"], json!(a), "{written}");
    assert_eq!((code, kind.as_str()), (400, "illegal_argument_exception"));
    assert!(
        reason.starts_with(&format!(
            "alias [{writes}] has more than one index associated with it ["
        )) && reason.ends_with("], can't execute a single index op"),
        "{reason}"
    );
    let hits: Vec<(&Value, &Value)> = searched["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| (&hit["_index"], &hit["_id"]))
        .collect();
    assert_eq!(
        hits,
        [(&json!(a), &json!("1")), (&json!(b), &json!("2"))],
        "{searched}"
    );
    assert_eq!(counted["count"], 3, "{counted}");
    assert_eq!(refreshed["_shards"]["successful"], 2, "{refreshed}");
    let mut names: Vec<&String> = mapping.as_object().unwrap().keys().collect();
    names.sort();
    assert_eq!(names, [&a, &b], "{mapping}");
}

#[tokio::test]
async fn aliases_write_only_through_a_write_index() {
    let p = unique_name("alias-write");
    let (a, b, both, off) = (
        format!("{p}-a"),
        format!("{p}-b"),
        format!("{p}-both"),
        format!("{p}-off"),
    );
    create(&a, json!({&both: {}, &off: {"is_write_index": false}})).await;
    create(&b, json!({&both: {}})).await;
    let no_writer = |alias: &str| {
        format!(
            "no write index is defined for alias [{alias}]. The write index may be explicitly disabled using \
             is_write_index=false or the alias points to multiple indices without one being designated as a write \
             index"
        )
    };

    let to_both = refused("PUT", &format!("/{both}/_doc/1"), Some(r#"{"x":1}"#)).await;
    let to_off = refused("PUT", &format!("/{off}/_doc/1"), Some(r#"{"x":1}"#)).await;
    let read_off = call("GET", &format!("/{off}/_doc/1"), None).await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    let illegal = "illegal_argument_exception".to_owned();
    assert_eq!(to_both, (400, illegal.clone(), no_writer(&both)));
    assert_eq!(to_off, (400, illegal, no_writer(&off)));
    assert_eq!(read_off.0, StatusCode::NOT_FOUND, "{}", read_off.1);
    assert_eq!(read_off.1["_index"], json!(a), "{}", read_off.1);
}

#[tokio::test]
async fn aliases_api_adds_lists_and_removes() {
    let p = unique_name("alias-api");
    let (a, b) = (format!("{p}-a"), format!("{p}-b"));
    let (m1, m2, f) = (format!("{p}-m1"), format!("{p}-m2"), format!("{p}-f"));
    create(&a, json!({})).await;
    create(&b, json!({})).await;
    let acknowledged = json!({"acknowledged": true});

    let added = ok(
        "POST",
        "/_aliases",
        Some(&json!({"actions": [
            {"add": {"indices": [&a, &b], "aliases": [&m1, &m2]}},
            {"add": {"index": &a, "alias": &f, "filter": {"term": {"x": 1}}, "is_write_index": true}},
        ]}).to_string()),
    )
    .await;
    let by_name = ok("GET", &format!("/_alias/{m1}"), None).await;
    let of_index = ok("GET", &format!("/{a}/_alias"), None).await;
    let by_pattern = ok("GET", &format!("/{p}-*/_alias/{p}-m*"), None).await;
    let nothing = ok("GET", &format!("/{a}/_alias/{p}-zz*"), None).await;
    let head_found = call("HEAD", &format!("/_alias/{f}"), None).await.0;
    let head_index = call("HEAD", &format!("/{b}/_alias/{f}"), None).await.0;
    let shown = ok("GET", &format!("/{a}"), None).await;

    let removed = ok(
        "POST",
        "/_aliases",
        Some(&json!({"actions": [{"remove": {"index": format!("{p}-*"), "alias": format!("{p}-m*")}}]}).to_string()),
    )
    .await;
    let after_remove = call("GET", &format!("/_alias/{m1}"), None).await;
    let missing_remove = refused(
        "POST",
        "/_aliases",
        Some(&json!({"actions": [{"remove": {"index": &a, "alias": &m1}}]}).to_string()),
    )
    .await;
    let tolerated = ok(
        "POST",
        "/_aliases",
        Some(
            &json!({"actions": [{"remove": {"index": &a, "alias": &m1, "must_exist": false}}]})
                .to_string(),
        ),
    )
    .await;
    let put = ok("PUT", &format!("/{b}/_alias/{m2}"), None).await;
    let deleted = ok("DELETE", &format!("/{b}/_alias/{m2}"), None).await;
    let delete_missing = refused("DELETE", &format!("/{b}/_alias/{m2}"), None).await;
    let dropped = ok(
        "POST",
        "/_aliases",
        Some(&json!({"actions": [{"remove_index": {"index": &b}}]}).to_string()),
    )
    .await;
    let head_dropped = call("HEAD", &format!("/{b}"), None).await.0;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    for answer in [&added, &removed, &tolerated, &put, &deleted, &dropped] {
        assert_eq!(answer, &acknowledged);
    }
    assert_eq!(
        by_name,
        json!({&a: {"aliases": {&m1: {}}}, &b: {"aliases": {&m1: {}}}})
    );
    let filtered = json!({"filter": {"term": {"x": 1}}, "is_write_index": true});
    assert_eq!(
        of_index,
        json!({&a: {"aliases": {&m1: {}, &m2: {}, &f: filtered}}})
    );
    assert_eq!(
        by_pattern,
        json!({&a: {"aliases": {&m1: {}, &m2: {}}}, &b: {"aliases": {&m1: {}, &m2: {}}}})
    );
    assert_eq!(nothing, json!({}));
    assert_eq!(
        (head_found, head_index),
        (StatusCode::OK, StatusCode::NOT_FOUND)
    );
    assert_eq!(shown[&a]["aliases"], of_index[&a]["aliases"]);
    assert_eq!(after_remove.0, StatusCode::NOT_FOUND);
    assert_eq!(
        after_remove.1,
        json!({"error": format!("alias [{m1}] missing"), "status": 404})
    );
    let not_found = |name: &str| {
        (
            404,
            "aliases_not_found_exception".to_owned(),
            format!("aliases [{name}] missing"),
        )
    };
    assert_eq!(missing_remove, not_found(&m1));
    assert_eq!(delete_missing, not_found(&m2));
    assert_eq!(head_dropped, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn aliases_refuse_what_opensearch_refuses() {
    let p = unique_name("alias-refused");
    let (a, b, w) = (format!("{p}-a"), format!("{p}-b"), format!("{p}-w"));
    create(&a, json!({&w: {"is_write_index": true}})).await;
    create(&b, json!({})).await;
    let add = |index: &str, alias: &str, writes: bool| {
        json!({"actions": [{"add": {"index": index, "alias": alias, "is_write_index": writes}}]})
            .to_string()
    };

    let cases = [
        (
            refused("PUT", &format!("/{a}/_alias/_bad"), None).await,
            (400, "invalid_alias_name_exception", "Invalid alias name [_bad]: must not start with '_', '-', or '+'".to_owned()),
        ),
        (
            refused("PUT", &format!("/{a}/_alias/x,y"), None).await,
            (
                400,
                "invalid_alias_name_exception",
                r#"Invalid alias name [x,y]: must not contain the following characters [ , ", *, \, <, |, ,, >, /, ?]"#.to_owned(),
            ),
        ),
        (
            refused("PUT", &format!("/{b}/_alias/{a}"), None).await,
            (
                400,
                "invalid_alias_name_exception",
                format!("Invalid alias name [{a}], an index exists with the same name as the alias"),
            ),
        ),
        (
            refused("PUT", &format!("/{w}"), None).await,
            (400, "invalid_index_name_exception", format!("Invalid index name [{w}], already exists as alias")),
        ),
        (
            refused("DELETE", &format!("/{w}"), None).await,
            (
                400,
                "illegal_argument_exception",
                format!("The provided expression [{w}] matches an alias, specify the corresponding concrete indices instead."),
            ),
        ),
        (
            refused("POST", "/_aliases", Some("")).await,
            (400, "parse_exception", "request body is required".to_owned()),
        ),
        (
            refused("POST", "/_aliases", Some(r#"{"actions":[]}"#)).await,
            (400, "illegal_argument_exception", "No action specified".to_owned()),
        ),
        (
            refused("POST", "/_aliases", Some(&add(&format!("{p}-missing"), "x", false))).await,
            (404, "index_not_found_exception", format!("no such index [{p}-missing]")),
        ),
        (
            refused(
                "POST",
                "/_aliases",
                Some(&json!({"actions": [{"add": {"index": &b, "alias": "x", "filter": {"nope": {}}}}]}).to_string()),
            )
            .await,
            (400, "illegal_argument_exception", "failed to parse filter for alias [x]".to_owned()),
        ),
    ];

    // OpenSearch lists the two write indices in no fixed order.
    let two_writers = refused("POST", "/_aliases", Some(&add(&b, &w, true))).await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    let (code, kind, reason) = two_writers;
    assert_eq!((code, kind.as_str()), (500, "illegal_state_exception"));
    assert!(
        [format!("{a},{b}"), format!("{b},{a}")]
            .iter()
            .any(|list| reason == format!("alias [{w}] has more than one write index [{list}]")),
        "{reason}"
    );
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
}

/// Each wildcard must match an index, also beside one that does and beside other actions; a list of aliases needs none.
#[tokio::test]
async fn a_wildcard_without_an_index_is_missing() {
    let p = unique_name("alias-wildcard");
    let (index, none) = (format!("{p}-a"), format!("{p}-none*"));
    create(&index, json!({})).await;
    let action =
        |kind: &str, indices: Value| json!({kind: {"indices": indices, "alias": format!("{p}-x")}});
    let add = action("add", json!([&index]));
    let both = json!({"actions": [action("add", json!([&index, &none]))]});
    let after = json!({"actions": [add, action("remove", json!([&none]))]});
    let deletes = json!({"actions": [{"remove_index": {"index": &none}}]});

    let refusals = [
        refused("PUT", &format!("/{none}/_alias/{p}-x"), None).await,
        refused("PUT", &format!("/{index},{none}/_alias/{p}-x"), None).await,
        refused("DELETE", &format!("/{none}/_alias/{p}-x"), None).await,
        refused("POST", "/_aliases", Some(&both.to_string())).await,
        refused("POST", "/_aliases", Some(&after.to_string())).await,
        refused("POST", "/_aliases", Some(&deletes.to_string())).await,
    ];
    let shown = ok("GET", &format!("/{index}/_alias"), None).await;
    let listed = ok("GET", &format!("/{none}/_alias"), None).await;
    delete_index_quietly(&index).await;

    for refusal in refusals {
        let reason = format!("no such index [{none}]");
        let expected = (404, "index_not_found_exception".to_owned(), reason);
        assert_eq!(refusal, expected);
    }
    assert_eq!(shown, json!({&index: {"aliases": {}}}));
    assert_eq!(listed, json!({}));
}

#[tokio::test]
async fn the_groups_of_a_collapse_have_what_the_filter_of_the_alias_finds() {
    let index = unique_name("alias-groups");
    let alias = format!("{index}-f");
    create(&index, json!({&alias: {"filter": {"term": {"x": 1}}}})).await;
    for (id, x) in [("1", 1), ("2", 2)] {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let doc = json!({"x": x, "group": 7}).to_string();
        assert_eq!(call("PUT", &path, Some(&doc)).await.0, StatusCode::CREATED);
    }
    let body = json!({"collapse": {"field": "group", "inner_hits": {"name": "all"}}}).to_string();
    let found = ok("POST", &format!("/{alias}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    let groups = found["hits"]["hits"].as_array().expect("hits");
    let ids: Vec<&Value> = groups
        .iter()
        .filter_map(|group| group["inner_hits"]["all"]["hits"]["hits"].as_array())
        .flatten()
        .map(|hit| &hit["_id"])
        .collect();
    assert_eq!(ids, ["1"]);
}
