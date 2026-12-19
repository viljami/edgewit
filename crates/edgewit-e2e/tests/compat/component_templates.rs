//! Component templates and `composed_of`, as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/#composable-index-templates>
//!
//! Names share one namespace on the server, so each test names them after its unique prefix.

use reqwest::StatusCode;
use serde_json::json;

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, get_index, put_index, unique_name},
};

async fn remove(index_template: &str, components: &[&str]) {
    let _ = call(
        "DELETE",
        &format!("/_index_template/{index_template}"),
        None,
    )
    .await;
    for component in components {
        let _ = call("DELETE", &format!("/_component_template/{component}"), None).await;
    }
}

#[tokio::test]
async fn an_index_takes_its_components_in_order_under_its_template() {
    let p = unique_name("ctpl");
    let (first, second) = (format!("{p}-c1"), format!("{p}-c2"));
    let first_body = json!({
        "template": {
            "settings": {"number_of_shards": 2},
            "mappings": {"properties": {"a": {"type": "keyword"}}},
            "aliases": {format!("{p}-alias"): {}},
        },
        "version": 3,
        "_meta": {"owner": "test"},
    });
    let second_body = json!({"template": {"mappings": {"properties": {"a": {"type": "text"}, "b": {"type": "long"}}}}});
    ok(
        "PUT",
        &format!("/_component_template/{first}"),
        Some(&first_body.to_string()),
    )
    .await;
    ok(
        "PUT",
        &format!("/_component_template/{second}"),
        Some(&second_body.to_string()),
    )
    .await;
    let template = json!({
        "index_patterns": [format!("{p}-*")],
        "composed_of": [first, second],
        "template": {"settings": {"number_of_replicas": 0}},
        "priority": 900,
    });
    ok(
        "PUT",
        &format!("/_index_template/{p}"),
        Some(&template.to_string()),
    )
    .await;

    let component = ok("GET", &format!("/_component_template/{first}"), None).await;
    let listed = ok("GET", &format!("/_index_template/{p}"), None).await;
    let index = format!("{p}-logs");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);
    let created = get_index(&index).await;
    let in_use = refused("DELETE", &format!("/_component_template/{second}"), None).await;

    delete_index_quietly(&index).await;
    remove(&p, &[&first, &second]).await;
    let mut stored = first_body;
    stored["template"]["settings"] = json!({"index": {"number_of_shards": "2"}});
    assert_eq!(
        component,
        json!({"component_templates": [{"name": first, "component_template": stored}]})
    );
    assert_eq!(
        listed["index_templates"][0]["index_template"]["composed_of"],
        json!([first, second])
    );
    assert_eq!(
        created["mappings"]["properties"],
        json!({"a": {"type": "text"}, "b": {"type": "long"}})
    );
    assert_eq!(created["settings"]["index"]["number_of_shards"], "2");
    assert_eq!(created["settings"]["index"]["number_of_replicas"], "0");
    assert_eq!(created["aliases"], json!({format!("{p}-alias"): {}}));
    assert_eq!(
        in_use,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!(
                "component templates [{second}] cannot be removed as they are still in use by index templates [{p}]"
            )
        )
    );
}

#[tokio::test]
async fn component_templates_refuse_what_opensearch_refuses() {
    let p = unique_name("ctpl-bad");
    ok(
        "PUT",
        &format!("/_component_template/{p}"),
        Some(r#"{"template":{}}"#),
    )
    .await;

    let cases = [
        (
            refused(
                "PUT",
                &format!("/_component_template/{p}?create=true"),
                Some(r#"{"template":{}}"#),
            )
            .await,
            (
                400,
                "illegal_argument_exception",
                format!("component template [{p}] already exists"),
            ),
        ),
        (
            refused(
                "PUT",
                &format!("/_component_template/{p}-UPPER"),
                Some(r#"{"template":{}}"#),
            )
            .await,
            (
                400,
                "invalid_index_template_exception",
                format!(
                    "index_template [{p}-UPPER] invalid, cause [Validation Failed: 1: name must be lower cased;]"
                ),
            ),
        ),
        (
            refused(
                "PUT",
                &format!("/_component_template/{p}-2"),
                Some(r#"{"foo":1}"#),
            )
            .await,
            (
                400,
                "x_content_parse_exception",
                "[1:2] [component_template] unknown field [foo]".to_owned(),
            ),
        ),
        (
            refused("PUT", &format!("/_component_template/{p}-2"), Some("{}")).await,
            (
                400,
                "illegal_argument_exception",
                "Required [template]".to_owned(),
            ),
        ),
        (
            refused("GET", &format!("/_component_template/{p}-missing"), None).await,
            (
                404,
                "resource_not_found_exception",
                format!("component template matching [{p}-missing] not found"),
            ),
        ),
        (
            refused("DELETE", &format!("/_component_template/{p}-missing"), None).await,
            (
                404,
                "index_template_missing_exception",
                format!("index_template [{p}-missing] missing"),
            ),
        ),
    ];
    let (head_found, _) = call("HEAD", &format!("/_component_template/{p}"), None).await;
    let (head_missing, _) = call("HEAD", &format!("/_component_template/{p}-missing"), None).await;

    remove("", &[&p]).await;
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
    assert_eq!(head_found, StatusCode::OK);
    assert_eq!(head_missing, StatusCode::NOT_FOUND);
}
