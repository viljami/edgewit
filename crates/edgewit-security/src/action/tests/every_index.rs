//! Endpoints on every index need their permission on all of them, `_all` in the path included (ADR 0361).

use rstest::rstest;

use super::{super::classify, Access, index};

#[rstest]
#[case::rank_eval_on_all(
    "POST",
    "/_rank_eval",
    index("indices:data/read/rank_eval", "*", false)
)]
#[case::search_template_on_all(
    "POST",
    "/_search/template",
    index("indices:data/read/search/template", "*", false)
)]
#[case::settings_of_all("GET", "/_settings", index("indices:monitor/settings/get", "*", false))]
#[case::one_setting_of_all(
    "GET",
    "/_settings/index.codec",
    index("indices:monitor/settings/get", "*", false)
)]
#[case::set_on_all(
    "PUT",
    "/_settings",
    index("indices:admin/settings/update", "*", false)
)]
#[case::all_as_name(
    "GET",
    "/_all/_search",
    index("indices:data/read/search", "_all", false)
)]
#[case::delete_all("DELETE", "/_all", index("indices:admin/delete", "_all", false))]
#[case::segments_of_all("GET", "/_segments", index("indices:monitor/segments", "*", false))]
#[case::shard_stores_of_all(
    "GET",
    "/_shard_stores",
    index("indices:monitor/shard_stores", "*", false)
)]
#[case::search_shards_of_all(
    "GET",
    "/_search_shards",
    index("indices:admin/shards/search_shards", "*", false)
)]
fn it_is_needed_on_all_of_them(#[case] method: &str, #[case] path: &str, #[case] needed: Access) {
    assert_eq!(classify(method, path), needed);
}
