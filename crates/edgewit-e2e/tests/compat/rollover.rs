//! `POST /{alias}/_rollover`, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/rollover/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

fn answer(old: &str, new: &str, rolled_over: bool, dry_run: bool, conditions: &Value) -> Value {
    json!({
        "acknowledged": rolled_over, "shards_acknowledged": rolled_over, "old_index": old, "new_index": new,
        "rolled_over": rolled_over, "dry_run": dry_run, "conditions": conditions,
    })
}

/// A template that maps `x` as `long` on `{p}-*`; returns its name.
async fn template_with_x(p: &str) -> String {
    let template = format!("{p}-template");
    let body = json!({
        "index_patterns": [format!("{p}-*")],
        "template": {"mappings": {"properties": {"x": {"type": "long"}}}},
    });
    ok(
        "PUT",
        &format!("/_index_template/{template}"),
        Some(&body.to_string()),
    )
    .await;
    template
}

#[tokio::test]
async fn rollover_moves_the_write_alias_when_a_condition_is_met() {
    let p = unique_name("roll");
    let alias = format!("{p}-w");
    let (first, second, third) = (
        format!("{p}-000001"),
        format!("{p}-000002"),
        format!("{p}-000003"),
    );
    let template = template_with_x(&p).await;
    let body = json!({"aliases": {&alias: {"is_write_index": true}}});
    assert_eq!(
        put_index(&first, Some(&body)).await.status(),
        StatusCode::OK
    );

    let not_yet = ok(
        "POST",
        &format!("/{alias}/_rollover"),
        Some(r#"{"conditions":{"max_docs":1}}"#),
    )
    .await;
    let (status, written) = call(
        "PUT",
        &format!("/{alias}/_doc/1?refresh=true"),
        Some(r#"{"x":1}"#),
    )
    .await;
    let dry = ok(
        "POST",
        &format!("/{alias}/_rollover?dry_run=true"),
        Some(r#"{"conditions":{"max_docs":1,"max_age":"1d","max_size":"1gb"}}"#),
    )
    .await;
    let rolled = ok(
        "POST",
        &format!("/{alias}/_rollover"),
        Some(r#"{"conditions":{"max_docs":1}}"#),
    )
    .await;
    let aliases = ok("GET", &format!("/_alias/{alias}"), None).await;
    let new_mapping = ok("GET", &format!("/{second}/_mapping"), None).await;
    let (status_after, written_after) =
        call("PUT", &format!("/{alias}/_doc/2"), Some(r#"{"x":2}"#)).await;
    let unconditional = ok("POST", &format!("/{alias}/_rollover"), None).await;

    for index in [&first, &second, &third] {
        delete_index_quietly(index).await;
    }
    let _ = call("DELETE", &format!("/_index_template/{template}"), None).await;
    assert_eq!(
        not_yet,
        answer(
            &first,
            &second,
            false,
            false,
            &json!({"[max_docs: 1]": false})
        )
    );
    assert_eq!(
        (status, &written["_index"]),
        (StatusCode::CREATED, &json!(first))
    );
    assert_eq!(
        dry,
        answer(
            &first,
            &second,
            false,
            true,
            &json!({"[max_docs: 1]": true, "[max_age: 1d]": false, "[max_size: 1gb]": false})
        )
    );
    assert_eq!(
        rolled,
        answer(
            &first,
            &second,
            true,
            false,
            &json!({"[max_docs: 1]": true})
        )
    );
    assert_eq!(
        aliases,
        json!({&first: {"aliases": {&alias: {"is_write_index": false}}}, &second: {"aliases": {&alias: {"is_write_index": true}}}})
    );
    assert_eq!(
        new_mapping[&second]["mappings"]["properties"],
        json!({"x": {"type": "long"}})
    );
    assert_eq!(
        (status_after, &written_after["_index"]),
        (StatusCode::CREATED, &json!(second))
    );
    assert_eq!(
        unconditional,
        answer(&second, &third, true, false, &json!({}))
    );
}

#[tokio::test]
async fn rollover_of_an_implicit_write_index_moves_the_alias() {
    let p = unique_name("roll-implicit");
    let alias = format!("{p}-only");
    let (old, named) = (format!("{p}-000005"), format!("{p}-named"));
    let body = json!({"aliases": {&alias: {}}});
    assert_eq!(put_index(&old, Some(&body)).await.status(), StatusCode::OK);

    let rolled = ok(
        "POST",
        &format!("/{alias}/_rollover/{named}"),
        Some(
            &json!({"settings": {"number_of_replicas": 0}, "aliases": {format!("{p}-extra"): {}}})
                .to_string(),
        ),
    )
    .await;
    let of_new = ok("GET", &format!("/{named}"), None).await;
    let of_old = ok("GET", &format!("/{old}/_alias"), None).await;
    let exists = refused("POST", &format!("/{alias}/_rollover/{old}"), None).await;

    delete_index_quietly(&old).await;
    delete_index_quietly(&named).await;
    assert_eq!(rolled, answer(&old, &named, true, false, &json!({})));
    assert_eq!(
        of_new[&named]["aliases"],
        json!({&alias: {}, format!("{p}-extra"): {}})
    );
    assert_eq!(
        of_new[&named]["settings"]["index"]["number_of_replicas"],
        "0"
    );
    assert_eq!(of_old, json!({&old: {"aliases": {}}}));
    assert_eq!(
        (exists.0, exists.1.as_str()),
        (400, "resource_already_exists_exception")
    );
}

#[tokio::test]
async fn rollover_refuses_what_opensearch_refuses() {
    let p = unique_name("roll-refused");
    let (index, alias, plain, plain_alias) = (
        format!("{p}-000001"),
        format!("{p}-w"),
        format!("{p}-plain"),
        format!("{p}-pw"),
    );
    assert_eq!(
        put_index(&index, Some(&json!({"aliases": {&alias: {}}})))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        put_index(&plain, Some(&json!({"aliases": {&plain_alias: {}}})))
            .await
            .status(),
        StatusCode::OK
    );
    let path = format!("/{alias}/_rollover");

    let cases = [
        (
            refused("POST", &path, Some(r#"{"conditions":{"bogus":1}}"#)).await,
            "x_content_parse_exception",
            "[1:24] [rollover] failed to parse field [conditions]".to_owned(),
        ),
        (
            refused("POST", &path, Some(r#"{"conditions":{"max_age":"x"}}"#)).await,
            "x_content_parse_exception",
            "[1:26] [rollover] failed to parse field [conditions]".to_owned(),
        ),
        (
            refused("POST", &format!("/{p}-missing/_rollover"), None).await,
            "illegal_argument_exception",
            format!("rollover target [{p}-missing] does not exist"),
        ),
        (
            refused("POST", &format!("/{index}/_rollover"), None).await,
            "illegal_argument_exception",
            "rollover target is a [concrete index] but one of [alias,data_stream] was expected"
                .to_owned(),
        ),
        (
            refused("POST", &format!("/{plain_alias}/_rollover"), None).await,
            "illegal_argument_exception",
            format!("index name [{plain}] does not match pattern '^.*-\\d+$'"),
        ),
    ];

    delete_index_quietly(&index).await;
    delete_index_quietly(&plain).await;
    for (got, kind, reason) in cases {
        assert_eq!(got, (400, kind.to_owned(), reason));
    }
}
