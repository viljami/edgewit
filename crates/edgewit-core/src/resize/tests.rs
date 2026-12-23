//! What `crates/edgewit-e2e/tests/compat/resize.rs` does not see: settings that OpenSearch does not show, and sizes.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Action, Request};
use crate::{
    catalog::IndexMeta,
    create_body::CreateBody,
    error::{ErrorKind, IndexError},
    settings::FOLLOWER_OF,
};

/// A source with `settings` and a write block.
fn source(settings: &Value) -> IndexMeta {
    let mut settings = settings.clone();
    settings["blocks.write"] = true.into();
    let body = json!({"settings": settings, "aliases": {"al": {}}}).to_string();
    let CreateBody {
        settings, aliases, ..
    } = CreateBody::parse(body.as_bytes()).unwrap();
    IndexMeta {
        settings,
        aliases,
        ..IndexMeta::new("source").unwrap()
    }
}

/// The create body that `action` with `body` gives for `source` of `bytes` bytes.
fn created(
    (action, body): (Action, &Value),
    source: &IndexMeta,
    bytes: u64,
) -> Result<Value, IndexError> {
    let request = Request::parse(action, "new", body.to_string().as_bytes())?;
    request.create_body(source, "new", || Ok(bytes))
}

fn split(shards: u32) -> (Action, Value) {
    let body = json!({"settings": {"index.number_of_shards": shards}});
    (Action::Split, body)
}

/// The new index splits as far as its source would, but one that had one shard starts over.
#[rstest]
#[case::given(json!({"number_of_shards": 2, "number_of_routing_shards": 8}), split(4), Some("8"))]
#[case::shrunk(json!({"number_of_shards": 3}), (Action::Shrink, json!({})), Some("768"))]
#[case::the_default(json!({"number_of_shards": 2}), split(4), None)]
#[case::one_shard(json!({"number_of_shards": 1, "number_of_routing_shards": 8}), split(5), None)]
fn the_routing_shards_stay(
    #[case] settings: Value,
    #[case] (action, body): (Action, Value),
    #[case] expected: Option<&str>,
) {
    let body = created((action, &body), &source(&settings), 0).unwrap();
    let routing = body["settings"].get("index.number_of_routing_shards");
    assert_eq!(routing.and_then(Value::as_str), expected, "{body}");
}

#[rstest]
#[case::exactly(400, 100, "4")]
#[case::a_byte_more(401, 100, "6")]
#[case::next_factor(250, 100, "3")]
#[case::empty(0, 100, "1")]
#[case::more_than_it_has(4000, 100, "12")]
fn a_largest_shard_size_gives_the_fewest_shards(
    #[case] bytes: u64,
    #[case] max: u64,
    #[case] shards: &str,
) {
    let source = source(&json!({"number_of_shards": 12}));
    let request = json!({"max_shard_size": format!("{max}b")});
    let body = created((Action::Shrink, &request), &source, bytes).unwrap();
    assert_eq!(body["settings"]["index.number_of_shards"], shards);
}

#[test]
fn a_follower_becomes_an_index_of_its_own() {
    let mut source = source(&json!({"number_of_replicas": 2, "priority": 4}));
    source.settings.follower_of = Some("leader".to_owned());
    let body = created((Action::Clone, &json!({})), &source, 0).unwrap();
    let settings = &body["settings"];
    assert_eq!(settings.get(FOLLOWER_OF), None, "{body}");
    assert_eq!(settings.get("index.number_of_replicas"), None, "{body}");
    assert_eq!(settings["index.priority"], "4", "{body}");
    assert_eq!(settings["index.blocks.write"], "true", "{body}");
    assert_eq!(body["aliases"], json!({}));
}

#[test]
fn a_metadata_block_hides_the_source() {
    let source = source(&json!({"blocks.metadata": true}));
    let refused = created((Action::Clone, &json!({})), &source, 0).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::ClusterBlockException);
}

/// Lists of an analyzer's settings stay lists.
#[test]
fn the_analyzers_are_copied() {
    let analysis = json!({"analyzer": {"mine": {"type": "custom", "tokenizer": "standard", "filter": ["lowercase"]}}});
    let source = source(&json!({ "analysis": analysis }));
    let body = created((Action::Clone, &json!({})), &source, 0).unwrap();
    let copy = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    assert_eq!(copy.settings.analysis, source.settings.analysis);
}
