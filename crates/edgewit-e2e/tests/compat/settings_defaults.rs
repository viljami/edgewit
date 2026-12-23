//! `include_defaults=true`: the settings an index or the cluster was not given.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-settings/>
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-settings/>

use serde_json::json;

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

async fn created() -> String {
    let name = unique_name("settings-defaults");
    put_index(&name, None).await;
    name
}

#[tokio::test]
async fn a_setting_is_a_default_until_it_is_set() {
    let index = created().await;
    let path = format!("/{index}/_settings");
    let with_defaults = format!("{path}?include_defaults=true&flat_settings=true");

    let before = ok("GET", &with_defaults, None).await;
    ok("PUT", &path, Some(r#"{"index.max_regex_length": 7}"#)).await;
    let after = ok("GET", &with_defaults, None).await;

    delete_index_quietly(&index).await;
    let name = "index.max_regex_length";
    assert_eq!(before[&index]["defaults"][name], "1000");
    assert_eq!(before[&index]["defaults"]["index.max_terms_count"], "65536");
    assert_eq!(before[&index]["settings"].get(name), None);
    assert_eq!(after[&index]["settings"][name], "7");
    assert_eq!(after[&index]["defaults"].get(name), None);
}

#[tokio::test]
async fn defaults_are_filtered_by_name_like_settings() {
    let index = created().await;
    let path = |names: &str| format!("/{index}/_settings/{names}?include_defaults=true");

    let default = ok("GET", &path("index.max_regex_length"), None).await;
    let set = ok("GET", &path("index.provided_name"), None).await;
    let neither = ok("GET", &path("index.nope"), None).await;
    let not_boolean = format!("/{index}/_settings?include_defaults=x");
    let not_boolean = refused("GET", &not_boolean, None).await;

    delete_index_quietly(&index).await;
    assert_eq!(
        default[&index],
        json!({"settings": {}, "defaults": {"index": {"max_regex_length": "1000"}}})
    );
    assert_eq!(
        set[&index],
        json!({"settings": {"index": {"provided_name": index}}, "defaults": {}})
    );
    assert_eq!(neither[&index], json!({"settings": {}, "defaults": {}}));
    assert_eq!(
        not_boolean,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Failed to parse value [x] as only [true] or [false] are allowed.".to_owned()
        )
    );
}

/// Which copy a search reads cannot be seen on one node, so `edgewit/tests/cluster/adaptive.rs` covers that.
#[tokio::test]
async fn searches_choose_the_fastest_copies_by_default() {
    let name = "cluster.routing.use_adaptive_replica_selection";
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let body = json!({"transient": {name: "sometimes"}}).to_string();

    let settings = ok("GET", path, None).await;
    let refusal = refused("PUT", "/_cluster/settings", Some(&body)).await;

    assert_eq!(settings["defaults"][name], "true");
    let reason = "Failed to parse value [sometimes] as only [true] or [false] are allowed.";
    assert_eq!(
        refusal,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.to_owned()
        )
    );
}
