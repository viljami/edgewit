use rstest::rstest;
use serde_json::{Value, json};

use super::own;

#[rstest]
#[case::flat(json!({"plugins.sql.enabled": false}), json!({"plugins.sql.enabled": false}))]
#[case::nested(json!({"plugins": {"ppl": {"enabled": null}}}), json!({"plugins.ppl.enabled": null}))]
#[case::each_kind(
    json!({"plugins.query.size_limit": 5, "plugins.calcite.enabled": false}),
    json!({"plugins.query.size_limit": 5, "plugins.calcite.enabled": false})
)]
#[case::others(json!({"cluster.max_shards_per_node": 9, "plugins.sqlite": 1, "plugins.*": null}), json!({}))]
#[case::of_the_operator(
    json!({"plugins.query.executionengine.spark.enabled": true, "plugins.query.datasources.enabled": false}),
    json!({})
)]
#[case::no_section(json!(1), json!({}))]
fn only_settings_of_sql_and_ppl_are_kept(#[case] sent: Value, #[case] kept: Value) {
    assert_eq!(
        own(&json!({ "persistent": sent, "other": {"plugins.sql.enabled": true} })),
        json!({"persistent": kept, "transient": {}})
    );
    assert_eq!(
        own(&json!({ "transient": sent })),
        json!({"persistent": {}, "transient": kept})
    );
}
