//! What the stored templates give an index.

use serde_json::json;

use super::*;
use crate::template::{parse, simulate::Asked};

#[test]
fn an_index_that_is_only_tried() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    let template = json!({
        "index_patterns": ["logs-*"],
        "template": {"aliases": {"{index}-search": {}}},
    });
    let template = parse("logs", template.to_string().as_bytes()).unwrap();
    engine.put_template("logs", template, true).unwrap();
    let tried = |name: &str| {
        engine
            .simulate_template(Asked::Index(name.to_owned(), None))
            .unwrap()
    };
    let found = tried("logs-1").unwrap();
    assert_eq!(found["template"]["aliases"], json!({"logs-1-search": {}}));
    assert_eq!(tried("other"), None);
}
