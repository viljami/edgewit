//! `_mappings` and `/_settings`: other names of `_mapping` and `/_all/_settings` (ADR 0237).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-mapping/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-settings/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::{call::ok, transcript::Transcript};

#[tokio::test]
async fn mappings_have_two_names() {
    let mut t = Transcript::create("other-names", &json!({})).await;
    let field = |name: &str| json!({"properties": {name: {"type": "keyword"}}}).to_string();
    for (method, path, name) in [
        ("PUT", "/{index}/_mappings", "a"),
        ("POST", "/{index}/_mapping", "b"),
        ("POST", "/{index}/_mappings", "c"),
    ] {
        t.send(method, path, Some(&field(name))).await;
    }
    t.send("GET", "/{index}/_mappings", None).await;
    t.send("GET", "/_mappings?filter_path={index}", None).await;
    assert_json_snapshot!(t.finish().await);
}

/// Other tests' indices are there too.
#[tokio::test]
async fn settings_of_every_index() {
    let settings = json!({"settings": {"max_result_window": 77}});
    let mut t = Transcript::create("every-setting", &settings).await;
    for path in [
        "/_settings/index.max_result_window?filter_path={index}",
        "/_settings/index.max_result_window,index.nope?filter_path={index}&flat_settings=true",
        "/_settings?filter_path={index}.settings.index.max_result_window",
    ] {
        t.send("GET", path, None).await;
    }
    assert_json_snapshot!(t.finish().await);
    let all = ok("GET", "/_settings/index.uuid", None).await;
    assert!(all.is_object(), "{all}");
}
