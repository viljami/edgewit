use super::*;

/// `terminate_after` takes the documents written first, over segments and past deleted ones, and `post_filter` and the
/// aggregations see no further.
#[rstest]
fn terminate_after_takes_what_was_written_first(items: Items) {
    for id in 6..=10 {
        items.put(&id.to_string(), &json!({"k": "z", "n": id}));
        items.engine.refresh("items").unwrap();
    }
    let (_, shard) = items.engine.index_for("items", "2").unwrap();
    shard.write("2", |_| Ok(Change::Delete)).unwrap();
    items.engine.refresh("items").unwrap();

    let found = items
        .search(&json!({
            "size": 10, "sort": ["_doc"], "terminate_after": 3,
            "post_filter": {"bool": {"must_not": [{"term": {"k": "a"}}]}},
            "aggs": {"every": {"value_count": {"field": "k"}}},
        }))
        .unwrap();
    let all = items.ids(&json!({
        "size": 3, "sort": ["_doc"], "query": {"bool": {"must_not": [{"term": {"k": "a"}}]}},
    }));

    let ids: Vec<&Value> = found.hits.iter().map(|hit| &hit["_id"]).collect();
    assert_eq!(ids, all.iter().collect::<Vec<_>>());
    assert_eq!(found.total, Some((3, true)));
    assert_eq!(found.terminated_early, Some(true));
}

/// A search that shows no hits still counts every match of a term, except in a segment with a deleted document.
#[rstest]
#[case::nothing_deleted(false, 5)]
#[case::one_deleted(true, 2)]
fn the_total_without_hits(items: Items, #[case] delete: bool, #[case] total: u64) {
    if delete {
        let (_, shard) = items.engine.index_for("items", "5").unwrap();
        shard.write("5", |_| Ok(Change::Delete)).unwrap();
        items.engine.refresh("items").unwrap();
    }

    let found = items
        .search(&json!({"size": 0, "terminate_after": 2}))
        .unwrap();

    assert_eq!(found.total, Some((total, true)));
    assert_eq!(found.terminated_early, Some(true));
}
