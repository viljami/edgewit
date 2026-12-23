//! `index.number_of_search_replicas` and `_scale` on a server without remote-backed storage: what they refuse.
//! `edgewit/tests/cluster/search_replicas.rs` covers a cluster that has it.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/separate-index-and-search-workloads/>

use rstest::rstest;
use serde_json::json;

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const NOT_REMOTE: &str =
    "To set index.number_of_search_replicas, index.remote_store.enabled must be set to true";

#[tokio::test]
async fn only_a_remote_backed_index_has_search_replicas() {
    let name = unique_name("search-replicas");
    let path = format!("/{name}");
    let body = json!({"settings": {"number_of_search_replicas": 1}}).to_string();
    let (status, kind, reason) = refused("PUT", &path, Some(&body)).await;
    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
    assert_eq!(reason, NOT_REMOTE);

    let none = json!({"settings": {"number_of_search_replicas": 0}});
    assert!(put_index(&name, Some(&none)).await.status().is_success());
    let shown = ok("GET", &format!("{path}/_settings"), None).await;
    let settings = format!("{path}/_settings");
    let body = json!({"index.number_of_search_replicas": 1}).to_string();
    let changed = refused("PUT", &settings, Some(&body)).await;

    delete_index_quietly(&name).await;
    let index = &shown[&name]["settings"]["index"];
    assert_eq!(index["number_of_search_replicas"], "0", "{shown}");
    assert_eq!((changed.0, changed.2.as_str()), (400, NOT_REMOTE));
}

#[rstest]
#[case::negative(json!(-1), "Failed to parse value [-1] for setting [index.number_of_search_replicas] must be >= 0")]
#[case::text(json!("x"), "Failed to parse value [x] for setting [index.number_of_search_replicas]")]
#[tokio::test]
async fn a_count_that_is_none_is_refused(#[case] count: serde_json::Value, #[case] expected: &str) {
    let path = format!("/{}", unique_name("search-replicas"));
    let body = json!({"settings": {"number_of_search_replicas": count}}).to_string();
    let (status, _, reason) = refused("PUT", &path, Some(&body)).await;
    assert_eq!((status, reason.as_str()), (400, expected));
}

#[rstest]
#[case::not_remote_backed(
    Some(r#"{"search_only": true}"#),
    400,
    "To scale to zero, index.remote_store.enabled must be enabled for index: {}"
)]
#[case::not_scaled(
    Some(r#"{"search_only": false}"#),
    500,
    "Index [{}] is not in search-only mode"
)]
#[case::unknown(
    Some(r#"{"search_only": true, "x": 1}"#),
    400,
    "Unknown parameter [x]. Only [search_only] is allowed."
)]
#[case::empty(Some("{}"), 400, "Parameter [search_only] is required")]
#[case::text(
    Some(r#"{"search_only": "x"}"#),
    400,
    "Parameter [search_only] must be a boolean (true or false)"
)]
#[case::no_body(None, 400, "Request body must be valid JSON")]
#[tokio::test]
async fn a_scale_is_refused(#[case] body: Option<&str>, #[case] code: u16, #[case] expected: &str) {
    let name = unique_name("scaled");
    assert!(put_index(&name, None).await.status().is_success());

    let (status, _, reason) = refused("POST", &format!("/{name}/_scale"), body).await;

    delete_index_quietly(&name).await;
    assert_eq!((status, reason), (code, expected.replace("{}", &name)));
}

#[rstest]
#[case::missing("no-such-index", 404, "no such index [no-such-index]")]
#[case::a_list("no-such-index,other", 404, "no such index [no-such-index,other]")]
#[case::a_pattern("no-such-*", 400, "Index [no-such-*] not found")]
#[tokio::test]
async fn one_index_that_exists_is_scaled(
    #[case] index: &str,
    #[case] code: u16,
    #[case] expected: &str,
) {
    let body = Some(r#"{"search_only": true}"#);
    let (status, _, reason) = refused("POST", &format!("/{index}/_scale"), body).await;
    assert_eq!((status, reason.as_str()), (code, expected));
}
