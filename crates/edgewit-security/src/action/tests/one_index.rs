//! The permissions of the endpoints of an index, and of the same without one, which is every index.

use rstest::rstest;

use super::{classify, index};

#[rstest]
#[case::refresh("POST", "_refresh", "indices:admin/refresh")]
#[case::flush("POST", "_flush", "indices:admin/flush")]
#[case::forcemerge("POST", "_forcemerge", "indices:admin/forcemerge")]
#[case::cache_clear("POST", "_cache/clear", "indices:admin/cache/clear")]
#[case::stats("GET", "_stats", "indices:monitor/stats")]
#[case::one_stat("GET", "_stats/docs", "indices:monitor/stats")]
#[case::segments("GET", "_segments", "indices:monitor/segments")]
#[case::upgrade("POST", "_upgrade", "indices:admin/upgrade")]
#[case::upgrade_status("GET", "_upgrade", "indices:monitor/upgrade")]
#[case::shard_stores("GET", "_shard_stores", "indices:monitor/shard_stores")]
#[case::search_shards("GET", "_search_shards", "indices:admin/shards/search_shards")]
#[case::recovery("GET", "_recovery", "indices:monitor/recovery")]
#[case::mapping("GET", "_mapping", "indices:admin/mappings/get")]
#[case::field_mapping("GET", "_mapping/field/a", "indices:admin/mappings/fields/get")]
#[case::settings("GET", "_settings", "indices:monitor/settings/get")]
#[case::a_setting("GET", "_settings/a", "indices:monitor/settings/get")]
#[case::put_settings("PUT", "_settings", "indices:admin/settings/update")]
#[case::field_caps("GET", "_field_caps", "indices:data/read/field_caps")]
#[case::analyze("POST", "_analyze", "indices:admin/analyze")]
#[case::validate("GET", "_validate/query", "indices:admin/validate/query")]
#[case::search("GET", "_search", "indices:data/read/search")]
#[case::count("GET", "_count", "indices:data/read/search")]
#[case::rank_eval("GET", "_rank_eval", "indices:data/read/rank_eval")]
#[case::search_template("GET", "_search/template", "indices:data/read/search/template")]
fn an_endpoint_needs_its_action_on_the_index_or_on_every_one(
    #[case] method: &str,
    #[case] endpoint: &str,
    #[case] action: &'static str,
) {
    assert_eq!(
        classify(method, &format!("/logs/{endpoint}")),
        index(action, "logs", false)
    );
    assert_eq!(
        classify(method, &format!("/{endpoint}")),
        index(action, "*", false)
    );
}

#[rstest]
#[case::get("GET", "_doc/1", "indices:data/read/get")]
#[case::exists("HEAD", "_doc/1", "indices:data/read/get")]
#[case::source("GET", "_source/1", "indices:data/read/get")]
#[case::delete("DELETE", "_doc/1", "indices:data/write/delete")]
#[case::term_vectors("GET", "_termvectors", "indices:data/read/tv")]
#[case::term_vectors_of_one("GET", "_termvectors/1", "indices:data/read/tv")]
#[case::explain("GET", "_explain/1", "indices:data/read/explain")]
#[case::delete_by_query("POST", "_delete_by_query", "indices:data/write/delete/byquery")]
#[case::update_by_query("POST", "_update_by_query", "indices:data/write/update/byquery")]
#[case::rollover("POST", "_rollover", "indices:admin/rollover")]
#[case::rollover_to_a_name("POST", "_rollover/logs-2", "indices:admin/rollover")]
#[case::point_in_time(
    "POST",
    "_search/point_in_time",
    "indices:data/read/point_in_time/create"
)]
fn an_endpoint_that_only_an_index_has_needs_its_action(
    #[case] method: &str,
    #[case] endpoint: &str,
    #[case] action: &'static str,
) {
    let path = format!("/logs/{endpoint}");
    assert_eq!(classify(method, &path), index(action, "logs", false));
}
