use edgewit_core::catalog::IndexMeta;
use rstest::rstest;
use serde_json::json;

use super::Table;

/// Two indices: one of 2 shards with a replica each, one of a single copy.
fn metas() -> impl Iterator<Item = IndexMeta> {
    [("a", 2, 1), ("b", 1, 0)]
        .into_iter()
        .map(|(name, shards, replicas)| {
            let mut meta = IndexMeta::new(name).unwrap();
            meta.settings.number_of_shards = shards;
            meta.settings.number_of_replicas = replicas;
            meta
        })
}

#[rstest]
#[case::indices(Table::Indices, 2, "Too many indices requested.", "INDICES")]
#[case::segments(
    Table::Segments,
    2,
    "Segments from too many indices requested.",
    "INDICES"
)]
#[case::shards(Table::Shards, 5, "Too many shards requested.", "SHARDS")]
fn a_table_is_as_long_as_its_limit(
    #[case] table: Table,
    #[case] size: u64,
    #[case] reason: &str,
    #[case] entity: &str,
) {
    assert!(table.within(size, metas()).is_ok());
    let refused = table.within(size - 1, metas()).unwrap_err();
    assert_eq!(refused.status(), 429);
    assert_eq!(
        json!(refused.cause()),
        json!({
            "type": "response_limit_breached_exception",
            "reason": reason,
            "response_limit": size - 1,
            "limit_entity": entity,
        })
    );
}
