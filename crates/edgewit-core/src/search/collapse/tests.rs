use std::sync::Arc;

use rstest::rstest;
use serde_json::json;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    restrict::{Restriction, Restrictions, apply},
    search::{self, query, request},
    shard::Change,
};

#[rstest]
#[case::hidden_by_a_role(Some(json!({"term": {"team": "x"}})), &["1", "3"])]
#[case::seen(None, &["1", "2", "3"])]
fn a_group_shows_what_the_role_may_read(
    #[case] role: Option<serde_json::Value>,
    #[case] shown: &[&str],
) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    let keyword = json!({"type": "keyword"});
    let fields = json!({"k": keyword, "team": keyword});
    meta.mappings = Mappings::parse(&json!({"properties": fields})).unwrap();
    engine.catalog().create(meta).unwrap();
    for (id, team) in [("1", "x"), ("2", "y"), ("3", "x")] {
        let (_, shard) = engine.index_for("a", id).unwrap();
        let source = json!({"k": "same", "team": team}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    engine.refresh("a").unwrap();

    let parse = |value: &serde_json::Value| json_tree::parse(&value.to_string()).unwrap();
    let restriction = Restriction {
        query: role.map(|role| query::parse(&parse(&role)).unwrap()),
        ..Restriction::default()
    };
    let (targets, filters) = engine.search_targets("a").unwrap();
    let restrictions = Restrictions::from([("a".to_owned(), restriction)]);
    let (targets, filters) = apply(targets, filters, &restrictions);
    let body = json!({"collapse": {"field": "k", "inner_hits": {"name": "all", "sort": ["_doc"]}}});
    let mut request = request::search(Some(&parse(&body)), None, None).unwrap();
    request.filters = filters;

    let hits = search::search(&targets, &request).unwrap().hits;
    let group = hits[0]["inner_hits"]["all"]["hits"]["hits"]
        .as_array()
        .unwrap();
    let ids: Vec<&str> = group.iter().filter_map(|hit| hit["_id"].as_str()).collect();
    assert_eq!((hits.len(), ids.as_slice()), (1, shown));
}
