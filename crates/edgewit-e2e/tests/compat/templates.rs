//! Composable index templates, as OpenSearch 3.10.1 answers them: the `_index_template` API, and what a matching
//! template gives a new index.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>
//!
//! Template names and patterns share one namespace on the server, so each test names them after its unique prefix.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

async fn put_template(name: &str, body: &Value) -> Value {
    ok(
        "PUT",
        &format!("/_index_template/{name}"),
        Some(&body.to_string()),
    )
    .await
}

async fn delete_template_quietly(name: &str) {
    let _ = call("DELETE", &format!("/_index_template/{name}"), None).await;
}

#[tokio::test]
async fn templates_give_new_indices_settings_mappings_and_aliases() {
    let p = unique_name("tpl");
    let (low, high) = (format!("{p}-low"), format!("{p}-high"));
    let template = json!({
        "index_patterns": format!("{p}-*"),
        "priority": 5,
        "version": 3,
        "_meta": {"owner": "tests"},
        "template": {
            "settings": {"index.refresh_interval": "5s", "index": {"number_of_replicas": 0}},
            "mappings": {"dynamic": "strict", "properties": {"o": {"properties": {"a": {"type": "long"}}}}},
            "aliases": {format!("{p}-all"): {}},
        },
    });
    let stored = put_template(&high, &template).await;
    let lower = put_template(
        &low,
        &json!({"index_patterns": [format!("{p}-*")], "priority": 1, "template": {"settings": {"number_of_replicas": 1}}}),
    )
    .await;
    let shown = ok("GET", &format!("/_index_template/{high}"), None).await;
    let both = ok("GET", &format!("/_index_template/{p}-*"), None).await;
    let index = format!("{p}-one");
    let created = put_index(
        &index,
        Some(&json!({
            "settings": {"refresh_interval": "2s"},
            "mappings": {"properties": {"o": {"properties": {"b": {"type": "long"}}}}},
            "aliases": {format!("{p}-own"): {}},
        })),
    )
    .await
    .status();
    let got = ok("GET", &format!("/{index}"), None).await;
    let other = format!("other-{p}");
    let unmatched = put_index(&other, None).await.status();
    let plain = ok("GET", &format!("/{other}"), None).await;

    delete_index_quietly(&index).await;
    delete_index_quietly(&other).await;
    delete_template_quietly(&high).await;
    delete_template_quietly(&low).await;
    assert_eq!(stored, json!({"acknowledged": true}));
    assert_eq!(lower, json!({"acknowledged": true}));
    assert_eq!(
        shown,
        json!({"index_templates": [{"name": &high, "index_template": {
            "index_patterns": [format!("{p}-*")],
            "template": {
                "settings": {"index": {"number_of_replicas": "0", "refresh_interval": "5s"}},
                "mappings": {"dynamic": "strict", "properties": {"o": {"properties": {"a": {"type": "long"}}}}},
                "aliases": {format!("{p}-all"): {}},
            },
            "composed_of": [],
            "priority": 5,
            "version": 3,
            "_meta": {"owner": "tests"},
        }}]})
    );
    let mut names: Vec<&str> = both["index_templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, [high.as_str(), low.as_str()]);
    assert_eq!(created, StatusCode::OK);
    let got = &got[&index];
    assert_eq!(
        got["aliases"],
        json!({format!("{p}-all"): {}, format!("{p}-own"): {}})
    );
    assert_eq!(
        got["mappings"],
        json!({"dynamic": "strict", "properties": {"o": {"properties": {"a": {"type": "long"}, "b": {"type": "long"}}}}})
    );
    assert_eq!(got["settings"]["index"]["number_of_replicas"], "0");
    assert_eq!(got["settings"]["index"]["refresh_interval"], "2s");
    assert_eq!(unmatched, StatusCode::OK);
    assert_eq!(plain[&other]["aliases"], json!({}));
}

#[tokio::test]
async fn templates_are_listed_checked_and_deleted() {
    let p = unique_name("tpl-api");
    let name = format!("{p}-t");
    put_template(&name, &json!({"index_patterns": [format!("{p}-*")]})).await;

    let head = call("HEAD", &format!("/_index_template/{name}"), None)
        .await
        .0;
    let head_missing = call("HEAD", &format!("/_index_template/{p}-missing"), None)
        .await
        .0;
    let shown = ok("GET", &format!("/_index_template/{name}"), None).await;
    let again = refused(
        "PUT",
        &format!("/_index_template/{name}?create=true"),
        Some(r#"{"index_patterns":["x-*"]}"#),
    )
    .await;
    let deleted = ok("DELETE", &format!("/_index_template/{name}"), None).await;
    let deleted_again = refused("DELETE", &format!("/_index_template/{name}"), None).await;
    let get_missing = refused("GET", &format!("/_index_template/{name}"), None).await;

    delete_template_quietly(&name).await;
    assert_eq!(
        (head, head_missing),
        (StatusCode::OK, StatusCode::NOT_FOUND)
    );
    assert_eq!(
        shown,
        json!({"index_templates": [{"name": &name, "index_template": {
            "index_patterns": [format!("{p}-*")],
        }}]})
    );
    assert_eq!(
        again,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("index template [{name}] already exists")
        )
    );
    assert_eq!(deleted, json!({"acknowledged": true}));
    assert_eq!(
        deleted_again,
        (
            404,
            "index_template_missing_exception".to_owned(),
            format!("index_template [{name}] missing")
        )
    );
    assert_eq!(
        get_missing,
        (
            404,
            "resource_not_found_exception".to_owned(),
            format!("index template matching [{name}] not found")
        )
    );
}

#[tokio::test]
async fn templates_refuse_what_opensearch_refuses() {
    let p = unique_name("tpl-refused");
    let first = format!("{p}-first");
    put_template(
        &first,
        &json!({"index_patterns": [format!("{p}-*")], "priority": 4}),
    )
    .await;
    let put = |name: &str, body: Value| {
        let path = format!("/_index_template/{name}");
        async move { refused("PUT", &path, Some(&body.to_string())).await }
    };
    let second = format!("{p}-second");

    let cases = [
        (
            put(
                &second,
                json!({"index_patterns": [format!("{p}-a*")], "priority": 4}),
            )
            .await,
            (
                400,
                "illegal_argument_exception",
                format!(
                    "index template [{second}] has index patterns [{p}-a*] matching patterns from existing templates \
                     [{first}] with patterns ({first} => [{p}-*]) that have the same priority [4], multiple index \
                     templates may not match during index creation, please use a different priority"
                ),
            ),
        ),
        (
            put(&second, json!({})).await,
            (
                400,
                "illegal_argument_exception",
                "Required [index_patterns]".to_owned(),
            ),
        ),
        (
            refused(
                "PUT",
                &format!("/_index_template/{second}"),
                Some(r#"{"index_patterns":["zz-*"],"bogus":1}"#),
            )
            .await,
            (
                400,
                "x_content_parse_exception",
                "[1:28] [index_template] unknown field [bogus]".to_owned(),
            ),
        ),
        (
            put(&second, json!({"index_patterns": ["zz-*"], "priority": -1})).await,
            (
                400,
                "action_request_validation_exception",
                "Validation Failed: 1: index template priority must be >= 0;".to_owned(),
            ),
        ),
        (
            put(&format!("{p}-UPPER"), json!({"index_patterns": ["zz-*"]})).await,
            (
                400,
                "invalid_index_template_exception",
                format!(
                    "index_template [{p}-UPPER] invalid, cause [Validation Failed: 1: name must be lower cased;]"
                ),
            ),
        ),
        (
            put(&second, json!({"index_patterns": ["_zz-*"]})).await,
            (
                400,
                "invalid_index_template_exception",
                format!(
                    "index_template [{second}] invalid, cause [Validation Failed: 1: index_pattern [_zz-*] must not start with '_';]"
                ),
            ),
        ),
        (
            put(
                &second,
                json!({"index_patterns": ["zz-*"], "composed_of": ["c1"]}),
            )
            .await,
            (
                400,
                "invalid_index_template_exception",
                format!(
                    "index_template [{second}] invalid, cause [index template [{second}] specifies component templates [c1] that do not exist]"
                ),
            ),
        ),
    ];

    delete_template_quietly(&first).await;
    delete_template_quietly(&second).await;
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
}
