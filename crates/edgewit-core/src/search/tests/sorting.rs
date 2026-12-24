use super::*;

/// 6,000 documents in two segments, longer than the blocks a sort reads its column in: `n` holds one, two or no whole
/// numbers, `d` one decimal or none, and only every fourth document has the whole number `r` and the decimal `s`.
#[fixture]
fn many(items: Items) -> Items {
    let mut meta = IndexMeta::new("many").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"}, "d": {"type": "double"}, "r": {"type": "long"}, "s": {"type": "double"}
    }}))
    .unwrap();
    items.engine.catalog().create(meta).unwrap();
    for id in 0..6_000_i64 {
        let n = id * 7_919 % 10_007;
        let small = f64::from(i32::try_from(n).unwrap()) / 1_000.0;
        let mut source = match id % 5 {
            0 => json!({}),
            1 => json!({"n": [n, 5_000 + n / 2], "d": small}),
            _ => json!({"n": n, "d": small}),
        };
        if id % 4 == 0 {
            source["r"] = n.into();
            source["s"] = small.into();
        }
        let (_, shard) = items.engine.index_for("many", &id.to_string()).unwrap();
        let source = source.to_string();
        shard
            .write(&id.to_string(), |_| Ok(Change::Index(source)))
            .unwrap();
        if id == 4_500 {
            items.engine.refresh("many").unwrap();
        }
    }
    items.engine.refresh("many").unwrap();
    items
}

/// The best hits come by the shortest way to them, a column read a block at a time, or through its lookup of values when
/// scores are asked for; a page of every hit reads each document. The page of 2,000 sorted by `r`
/// or `s` ends among documents without it, in the order of `n`.
#[rstest]
#[case::plain(&json!({}))]
#[case::missing_first(&json!({"missing": "_first"}))]
#[case::missing_in_between(&json!({"missing": 4}))]
#[case::missing_before(&json!({"missing": -3}))]
#[case::missing_after(&json!({"missing": 20_000}))]
#[case::min(&json!({"mode": "min"}))]
#[case::max(&json!({"mode": "max"}))]
#[case::sum(&json!({"mode": "sum"}))]
#[case::avg(&json!({"mode": "avg"}))]
#[case::median(&json!({"mode": "median"}))]
#[case::as_long(&json!({"numeric_type": "long"}))]
#[case::as_double(&json!({"numeric_type": "double"}))]
fn a_small_page_starts_as_the_whole_answer(many: Items, #[case] parameters: &Value) {
    let page = |field: &str, order: &str, tie: &str, size: usize, scores: bool| {
        let mut entry = parameters.clone();
        entry["order"] = order.into();
        let mut sort = vec![json!({ field: entry })];
        if !tie.is_empty() {
            sort.push(json!({tie: "desc"}));
        }
        let body = json!({"size": size, "sort": sort, "track_scores": scores});
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let hits = search(&many.engine.targets("many").unwrap(), &request)
            .unwrap()
            .hits;
        hits.iter()
            .map(|hit| format!("{} {}", hit["_id"], hit["sort"]))
            .collect::<Vec<_>>()
    };
    for (field, other) in [("n", "d"), ("d", "n"), ("r", "n"), ("s", "n")] {
        for order in ["asc", "desc"] {
            for tie in ["", other] {
                let all = page(field, order, tie, 6_000, false);
                assert_eq!(all.len(), 6_000);
                for (size, scores) in [
                    (1, false),
                    (12, false),
                    (12, true),
                    (1_000, true),
                    (2_000, true),
                ] {
                    assert_eq!(
                        page(field, order, tie, size, scores),
                        all[..size],
                        "{field} {order} {tie}"
                    );
                }
            }
        }
    }
}

/// Keywords of several values, in two shards.
#[fixture]
fn tags(items: Items) -> Items {
    let mut meta = IndexMeta::new("tags").unwrap();
    meta.settings.number_of_shards = 2;
    meta.mappings = Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}}})).unwrap();
    items.engine.catalog().create(meta).unwrap();
    for (id, tags) in [
        ("1", json!(["b", "y"])),
        ("2", json!(["c", "a"])),
        ("3", json!("x")),
    ] {
        let (_, shard) = items.engine.index_for("tags", id).unwrap();
        let source = json!({ "k": tags }).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    items.engine.refresh("tags").unwrap();
    items
}

fn ids(items: &Items, body: &Value) -> Vec<String> {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let hits = search(&items.engine.targets("tags").unwrap(), &request)
        .unwrap()
        .hits;
    hits.iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect()
}

#[rstest]
#[case::lowest(&json!({"k": "asc"}), ["2", "1", "3"])]
#[case::highest(&json!({"k": "desc"}), ["1", "3", "2"])]
#[case::highest_first_up(&json!({"k": {"order": "asc", "mode": "max"}}), ["2", "3", "1"])]
#[case::lowest_first_down(&json!({"k": {"order": "desc", "mode": "min"}}), ["3", "1", "2"])]
fn a_keyword_sorts_by_one_of_its_values(
    tags: Items,
    #[case] sort: &Value,
    #[case] expected: [&str; 3],
) {
    assert_eq!(ids(&tags, &json!({ "sort": sort })), expected);
}

#[rstest]
fn shard_doc_goes_shard_by_shard(tags: Items) {
    let sorted = |order: &str, size: usize| {
        ids(
            &tags,
            &json!({"size": size, "sort": [{"_shard_doc": order}]}),
        )
    };
    let mut up = sorted("asc", 3);
    let down = sorted("desc", 3);
    assert_eq!(sorted("desc", 1), down[..1]);
    up.reverse();
    assert_eq!(up, down);
}

/// Lucene's doc ids follow the order segments were written in, and `_doc` and full ties sort by them: so documents of
/// later refreshes come after earlier ones, whatever order tantivy lists the segments in (#134).
#[rstest]
fn doc_order_follows_the_order_segments_were_written(items: Items) {
    for id in 6..=10 {
        items.put(&id.to_string(), &json!({"k": "z"}));
        items.engine.refresh("items").unwrap();
    }
    let segments = items.targets()[0].1.searcher().segment_readers().len();

    let by_doc = items.ids(&json!({"size": 10, "sort": ["_doc"]}));
    let ties =
        items.ids(&json!({"size": 5, "query": {"term": {"k": "z"}}, "sort": [{"k": "asc"}]}));

    assert!(segments > 1, "{segments} segments");
    assert_eq!(by_doc, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]);
    assert_eq!(ties, ["6", "7", "8", "9", "10"]);
}
