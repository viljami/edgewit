//! Derived fields without a node around them. The compat tests (`derived_fields.rs`) compare the answers with those of
//! OpenSearch.

use std::{path::Path, sync::Arc};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
    json_tree,
    mapping::Mappings,
    search::{self, SearchResult, expensive, request},
    settings::Update,
    shard::Change,
};

const MEMORY: usize = 15 << 20;

struct Lines {
    _dir: TempDir,
    engine: Engine,
}

impl Lines {
    fn put(&self, id: &str, source: &Value) {
        let (_, shard) = self.engine.index_for("lines", id).unwrap();
        let source = source.to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }

    fn search(&self, body: &Value) -> Result<SearchResult, IndexError> {
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None)?;
        search::search(&self.engine.targets("lines").unwrap(), &request)
    }

    fn ids(&self, query: &Value) -> Vec<String> {
        let body = json!({"query": query, "size": 2000, "sort": "_doc"});
        let hits = self.search(&body).unwrap().hits.into_iter();
        let ids = hits.map(|hit| hit["_id"].as_str().unwrap().to_owned());
        ids.collect()
    }
}

fn open(dir: &Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, MEMORY);
    engine.recover().unwrap();
    engine
}

/// 1,500 documents in two segments: `n` counts from 0, and `t` has `even` or `odd`.
#[fixture]
fn lines() -> Lines {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("lines").unwrap();
    meta.mappings = Mappings::parse(&json!({
        "properties": {"n": {"type": "integer"}, "t": {"type": "text"}},
        "derived": {
            "tenth": {"type": "long", "script": "emit(doc['n'].value / 10)"},
            "word": {"type": "keyword", "script": "emit(doc['n'].value % 2 == 0 ? 'even' : 'odd')"},
            "line": {"type": "text", "script": "emit((doc['n'].value % 2 == 0 ? 'even' : 'odd') + ' number')"},
            "even": {
                "type": "keyword", "prefilter_field": "t",
                "script": "if (doc['n'].value % 2 == 1) { throw new Exception('odd') } emit('even')",
            },
            "late": {
                "type": "long",
                "script": "if (doc['n'].value > 1200) { throw new Exception('late') } emit(doc['n'].value)",
            },
            "guessed": {"type": "object", "script": "emit('{\"n\": ' + doc['n'].value + '}')"},
        },
    }))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let lines = Lines { _dir: dir, engine };
    for n in 0..1500 {
        let word = if n % 2 == 0 { "even" } else { "odd" };
        lines.put(&n.to_string(), &json!({"n": n, "t": word}));
        if n == 700 {
            lines.engine.refresh("lines").unwrap();
        }
    }
    lines.engine.refresh("lines").unwrap();
    lines
}

/// The first cause of `error`.
fn root(error: &IndexError) -> String {
    let mut error = error.clone();
    while let Some(cause) = error.detail.as_ref().and_then(|detail| {
        let cause = detail.caused_by.clone();
        cause.or_else(|| detail.cause.clone())
    }) {
        error = cause;
    }
    error.reason
}

fn total(found: &SearchResult) -> u64 {
    found.total.unwrap().0
}

#[rstest]
#[case::one(json!({"term": {"tenth": 70}}), (700..710).collect())]
#[case::across_segments(json!({"range": {"tenth": {"gte": 69, "lt": 71}}}), (690..710).collect())]
#[case::alone_among_many(json!({"term": {"tenth": 149}}), (1490..1500).collect())]
#[case::with_another(
    json!({"bool": {"filter": [{"term": {"tenth": 3}}, {"term": {"word": "odd"}}]}}),
    vec![31, 33, 35, 37, 39]
)]
#[case::without(
    json!({"bool": {"filter": {"term": {"tenth": 3}}, "must_not": {"term": {"word": "odd"}}}}),
    vec![30, 32, 34, 36, 38]
)]
#[case::in_objects(json!({"terms": {"guessed.n": [3, 1400]}}), vec![3, 1400])]
fn a_query_finds_what_scripts_give(lines: Lines, #[case] query: Value, #[case] found: Vec<u32>) {
    let found: Vec<String> = found.iter().map(ToString::to_string).collect();

    assert_eq!(lines.ids(&query), found);
}

#[rstest]
fn deleted_documents_are_not_asked(lines: Lines) {
    for id in ["701", "1201"] {
        let (_, shard) = lines.engine.index_for("lines", id).unwrap();
        shard.write(id, |_| Ok(Change::Delete)).unwrap();
    }
    lines.engine.refresh("lines").unwrap();

    let found = lines.ids(&json!({"term": {"tenth": 70}}));

    assert_eq!(found.len(), 9);
    assert!(!found.contains(&"701".to_owned()));
}

/// Of a field of the mapping, scripts see that it is there and not what its own script gives.
#[rstest]
fn other_scripts_see_no_values(lines: Lines) {
    let ask = |script: &str| {
        let ids = json!({"ids": {"values": ["7"]}});
        let query = json!({"bool": {"filter": [ids, {"script": {"script": script}}]}});
        let own = json!({"mine": {"type": "long", "script": "emit(1)"}});
        lines
            .search(&json!({"query": query, "derived": own}))
            .map(|found| total(&found))
            .map_err(|why| root(&why))
    };

    assert_eq!(ask("doc.containsKey('word') && doc['word'].empty"), Ok(1));
    assert_eq!(ask("doc.containsKey('mine')"), Ok(0));
    assert_eq!(
        ask("doc['mine'].empty").unwrap_err(),
        "No field found for [mine] in mapping"
    );
}

/// These look the words of a field up, and OpenSearch 3.10.1 looks in the index of the shard, where none are.
#[rstest]
#[case::fuzzy(json!({"fuzzy": {"word": "odf"}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"line": "odd num"}}))]
#[case::pattern(json!({"query_string": {"query": "word:od*"}}))]
#[case::fuzzy_text(json!({"query_string": {"query": "word:odf~1"}}))]
#[case::expression(json!({"query_string": {"query": "word:/o.d/"}}))]
fn words_are_looked_up_among_the_values(lines: Lines, #[case] query: Value) {
    let found = lines.ids(&json!({"bool": {"filter": [{"term": {"tenth": 3}}, query]}}));

    assert_eq!(found, ["31", "33", "35", "37", "39"]);
}

#[rstest]
fn a_field_exists_where_its_script_gives_a_value(lines: Lines) {
    let exists = json!({"exists": {"field": "late"}});

    let found = lines.ids(&json!({"bool": {"filter": [{"range": {"n": {"lt": 3}}}, exists]}}));

    assert_eq!(found, ["0", "1", "2"]);
}

/// The script fails on every document that has not the word, so none of them was asked.
#[rstest]
fn a_prefilter_spares_runs(lines: Lines) {
    assert_eq!(lines.ids(&json!({"term": {"even": "even"}})).len(), 750);
}

/// Some documents are looked at ahead of those that the search asks for. What fails there does not count.
#[rstest]
fn an_error_counts_once_the_search_gets_there(lines: Lines) {
    let first = json!({"query": {"range": {"late": {"lt": 5}}}, "terminate_after": 2});
    let all = json!({"query": {"term": {"late": 1}}});

    assert_eq!(total(&lines.search(&first).unwrap()), 2);
    assert_eq!(root(&lines.search(&all).unwrap_err()), "late");
}

#[rstest]
fn an_index_that_does_not_allow_them_has_none(lines: Lines) {
    let own = json!({"derived": {"x": {"type": "long", "script": "emit(1)"}}});
    let mut targets = lines.engine.targets("lines").unwrap();
    let changes = json!({"index.query.derived_field.enabled": false});
    let own_settings = Update::from_body(changes.to_string().as_bytes()).unwrap();
    let (name, uuid) = (targets[0].0.name.clone(), targets[0].0.uuid.clone());
    let mappings = targets[0].0.mappings.clone();
    let settings = &mut targets[0].0.settings;
    settings
        .update(&own_settings, &name, &uuid, &mappings, false)
        .unwrap();
    let ask = |body: &Value| {
        let node = json_tree::parse(&body.to_string()).unwrap();
        search::search(&targets, &request::search(Some(&node), None, None).unwrap())
    };

    let found = ask(&json!({"query": {"term": {"tenth": 70}}})).unwrap();
    let refused = ask(&own).unwrap_err();

    assert_eq!(total(&found), 0);
    assert_eq!(
        root(&refused),
        "[derived field] queries cannot be executed when 'index.query.derived_field.enabled' or 'search.derived_field.enabled' is set to false."
    );
    assert!(expensive::derived_are_allowed());
}
