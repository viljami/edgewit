use std::{fs, path::Path, sync::Arc};

use serde_json::{Value, json};

use crate::{
    analysis::dictionaries::tests::folder,
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    error::{ErrorKind, IndexError},
};

fn index(name: &str, body: &Value) -> IndexMeta {
    let parsed = CreateBody::read(body.to_string().as_bytes()).unwrap();
    IndexMeta {
        settings: parsed.settings,
        mappings: parsed.mappings,
        ..IndexMeta::new(name).unwrap()
    }
}

/// An engine with the index `cars` of two shards, whose analyzer `later` reads `refreshed.txt` again and `once` does not, and
/// `plain`, which defines no analyzer.
fn cars(dir: &Path) -> Engine {
    let analyzer = |filter: &str| json!({"tokenizer": "standard", "filter": [filter]});
    let filter = |updateable: bool| json!({"type": "synonym", "synonyms_path": "refreshed.txt", "updateable": updateable});
    let analysis = json!({
        "filter": {"later": filter(true), "once": filter(false)},
        "analyzer": {"later": analyzer("later"), "once": analyzer("once")},
    });
    let text = json!({"type": "text", "search_analyzer": "later"});
    let cars = json!({
        "settings": {"number_of_shards": 2, "analysis": analysis},
        "mappings": {"properties": {"t": text}},
    });
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    for meta in [index("cars", &cars), index("plain", &json!({}))] {
        engine.catalog().create(meta).unwrap();
    }
    engine.recover().unwrap();
    engine
}

/// What `analyzer` of `cars` makes of `car`.
fn car(engine: &Engine, analyzer: &str) -> Vec<String> {
    let meta = engine.catalog().get("cars").unwrap();
    let analyzer = meta.mappings.analyzers.analyzer(analyzer).unwrap();
    let tokens = analyzer.analyze("car").into_iter();
    tokens.map(|token| token.text).collect()
}

type Refreshed = (Vec<String>, u64, Vec<(u32, String)>);

/// The names of the indices, the copies refreshed, and what failed on which shard.
fn ran(engine: &Engine, expr: &str) -> Result<Refreshed, IndexError> {
    let ran = engine.refresh_analyzers(expr)?;
    let indices = ran.indices.into_iter().map(|meta| meta.name).collect();
    let failed = ran.failed.into_iter();
    let failed = failed.map(|copy| (copy.shard, copy.error.reason)).collect();
    Ok((indices, ran.done, failed))
}

#[test]
fn updateable_analyzers_read_their_files_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = folder().path().join("refreshed.txt");
    fs::write(&file, "car, auto").unwrap();
    let engine = cars(dir.path());
    let all = vec!["cars".to_owned(), "plain".to_owned()];
    let one = vec!["cars".to_owned()];

    fs::write(&file, "car, automobile").unwrap();
    assert_eq!(car(&engine, "later"), ["car", "auto"]);
    assert_eq!(ran(&engine, "_all").unwrap(), (all, 3, vec![]));
    assert_eq!(car(&engine, "later"), ["car", "automobile"]);
    assert_eq!(car(&engine, "once"), ["car", "auto"]);

    // An index whose file is gone keeps the words it has.
    fs::remove_file(&file).unwrap();
    let why = "IOException while reading synonyms_path_path: file not readable";
    let failed = [0, 1].map(|shard| (shard, why.to_owned())).to_vec();
    assert_eq!(ran(&engine, "cars").unwrap(), (one, 0, failed));
    assert_eq!(car(&engine, "later"), ["car", "automobile"]);

    engine.close("cars").unwrap();
    let closed = ran(&engine, "cars").unwrap_err();
    assert_eq!(closed.kind, ErrorKind::IndexClosedException);
}
