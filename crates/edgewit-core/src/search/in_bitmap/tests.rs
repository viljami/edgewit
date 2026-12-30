use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

/// 1 and -1.
const FEW: &str = "OjAAAAIAAAAAAAAA//8AABgAAAAaAAAAAQD//w==";
/// 0 to 4999, -1 and the smallest `int`.
const MANY: &str = "OzACAP8AAIcTAIAAAP//AAABAAAAhxMBAAAAAAABAP//AAA=";
/// 1 and -1 as `long`s.
const FEW_LONGS: &str = "AgAAAAAAAAAAAAAAOjAAAAEAAAAAAAAAEAAAAAEA/////zowAAABAAAA//8AABAAAAD//w==";
/// 0 to 4999 and -1 as `long`s.
const MANY_LONGS: &str = "AgAAAAAAAAAAAAAAOzAAAP8AAIcTAQAAAIcT/////zswAAD///8AAAEA//8AAA==";

/// The ids of the documents that `query` finds, in order. Each has its id as a number in three fields.
fn found(query: &Value) -> Vec<i64> {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("numbers").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "int": {"type": "integer"}, "long": {"type": "long"},
        "each": {"type": "nested", "properties": {"int": {"type": "integer"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for number in [1, 4999, 5000, -1, -2, i64::from(i32::MIN)] {
        let id = number.to_string();
        let source =
            json!({"int": number, "long": number, "each": [{"int": number}, {"int": 9999}]});
        let (_, shard) = engine.index_for("numbers", &id).unwrap();
        let change = |_: Option<_>| Ok(Change::Index(source.to_string()));
        shard.write(&id, |_| change(None::<()>)).unwrap();
    }
    engine.refresh("numbers").unwrap();
    let (targets, _) = engine.search_targets("numbers").unwrap();
    let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
    let parsed = request::search(Some(&node), None, None).unwrap();
    let found = search::search(&targets, &parsed).unwrap();
    let ids = found.hits.iter().map(|hit| hit["_id"].as_str().unwrap());
    let mut ids: Vec<i64> = ids.map(|id| id.parse().unwrap()).collect();
    ids.sort_unstable();
    ids
}

fn within(field: &str, bitmap: &str) -> Value {
    json!({"terms": {field: [bitmap], "value_type": "bitmap"}})
}

/// OpenSearch finds nothing with a bitmap that has a number below 0.
#[rstest]
#[case::few("int", FEW, &[-1, 1])]
#[case::many("int", MANY, &[-2_147_483_648, -1, 1, 4999])]
#[case::few_longs("long", FEW_LONGS, &[-1, 1])]
#[case::many_longs("long", MANY_LONGS, &[-1, 1, 4999])]
fn numbers_below_zero_are_found(#[case] field: &str, #[case] bitmap: &str, #[case] ids: &[i64]) {
    assert_eq!(found(&within(field, bitmap)), ids);
}

#[rstest]
#[case::few(FEW, &[-1, 1])]
#[case::many(MANY, &[-2_147_483_648, -1, 1, 4999])]
fn a_bitmap_finds_objects(#[case] bitmap: &str, #[case] ids: &[i64]) {
    let query = json!({"nested": {"path": "each", "query": within("each.int", bitmap)}});
    assert_eq!(found(&query), ids);
}

/// Clauses with other bitmaps are other clauses, though they are as long.
#[test]
fn bitmaps_are_told_apart() {
    let other = FEW.replace("AQD//", "AgD//");
    assert_ne!(other, FEW);
    let clauses = json!([within("int", FEW), within("int", &other)]);

    assert_eq!(found(&json!({"bool": {"must": clauses}})), [-1]);
}
