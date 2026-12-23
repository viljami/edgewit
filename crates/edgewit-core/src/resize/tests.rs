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
    index(&settings)
}

fn index(settings: &Value) -> IndexMeta {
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

#[test]
fn an_endpoint_names_its_action() {
    let names = ["_clone", "_split", "_shrink", "_resize"]
        .map(|endpoint| Action::of(endpoint).map(Action::name));
    assert_eq!(names, [Some("clone"), Some("split"), Some("shrink"), None]);
}

/// The errors for a number of shards that an action cannot reach, as OpenSearch 3.10.1 words them.
#[rstest]
#[case::as_many(Action::Clone, 4, 4, None)]
#[case::clone_to_more(
    Action::Clone,
    4,
    8,
    Some("the number of target shards (8) must be the same as the number of source shards (4)")
)]
#[case::a_factor(Action::Shrink, 4, 2, None)]
#[case::shrink_to_more(
    Action::Shrink,
    4,
    8,
    Some("the number of target shards [8] must be less that the number of source shards [4]")
)]
#[case::no_factor(
    Action::Shrink,
    4,
    3,
    Some("the number of source shards [4] must be a multiple of [3]")
)]
#[case::a_multiple(Action::Split, 4, 8, None)]
#[case::split_into_as_many(Action::Split, 4, 4, None)]
#[case::shrink_to_as_many(Action::Shrink, 4, 4, None)]
#[case::split_to_fewer(
    Action::Split,
    4,
    2,
    Some("the number of source shards [4] must be less that the number of target shards [2]")
)]
#[case::no_multiple(
    Action::Split,
    4,
    6,
    Some("the number of source shards [4] must be a factor of [6]")
)]
#[case::past_the_routing_shards(
    Action::Split,
    4,
    32,
    Some("the number of routing shards [16] must be a multiple of the target shards [32]")
)]
#[case::one_shard_into_any(Action::Split, 1, 5, None)]
fn the_number_of_shards_an_action_reaches(
    #[case] action: Action,
    #[case] from: u32,
    #[case] to: u32,
    #[case] refused: Option<&str>,
) {
    let source = source(&json!({"number_of_shards": from, "number_of_routing_shards": 16}));
    let body = json!({"settings": {"index.number_of_shards": to}});
    let created = created((action, &body), &source, 0);
    assert_eq!(created.err().map(|error| error.reason).as_deref(), refused);
}

/// Each names one thing wrong with a request, the first with none.
#[rstest]
#[case::nothing(Action::Shrink, json!({"max_shard_size": "1b"}), None)]
#[case::a_split_without_shards(Action::Split, json!({}), Some("index.number_of_shards is required for split operations"))]
#[case::a_size_for_a_split(Action::Split, json!({"max_shard_size": "1b", "settings": {"index.number_of_shards": 2}}),
    Some("Unsupported parameter [max_shard_size]"))]
#[case::a_size_and_shards(Action::Shrink, json!({"max_shard_size": "1b", "settings": {"index.number_of_shards": 2}}),
    Some("Cannot set max_shard_size and index.number_of_shards at the same time!"))]
#[case::no_size(Action::Shrink, json!({"max_shard_size": "0b"}), Some("max_shard_size must be greater than 0"))]
#[case::a_block(Action::Clone, json!({"settings": {"index.blocks.metadata": true}}),
    Some("target index [new] will be blocked by [index.blocks.metadata=true]"))]
#[case::routing_shards(Action::Clone, json!({"settings": {"index.number_of_routing_shards": 8}}),
    Some("cannot provide index.number_of_routing_shards on resize"))]
fn a_request_says_what_is_wrong_with_it(
    #[case] action: Action,
    #[case] body: Value,
    #[case] refused: Option<&str>,
) {
    let parsed = Request::parse(action, "new", body.to_string().as_bytes());
    match refused {
        None => assert!(parsed.is_ok()),
        Some(reason) => {
            let err = parsed.unwrap_err().reason;
            assert!(err.contains(reason), "{err}");
        }
    }
}

/// A `read_only` block stops the writes too, but the new index must not copy it.
#[rstest]
#[case::copied(json!({}), Some("which is copied from the source index [source]"))]
#[case::taken_away(json!({"settings": {"index.blocks.read_only": null}}), None)]
fn a_read_only_source_needs_a_new_index_without_the_block(
    #[case] body: Value,
    #[case] refused: Option<&str>,
) {
    let source = index(&json!({"blocks.read_only": true}));
    match (created((Action::Clone, &body), &source, 0), refused) {
        (Ok(body), None) => assert_eq!(body["settings"].get("index.blocks.read_only"), None),
        (Err(err), Some(reason)) => assert!(err.reason.contains(reason), "{}", err.reason),
        (answer, _) => panic!("{answer:?}"),
    }
}

#[test]
fn a_source_that_takes_writes_is_refused() {
    let source = index(&json!({}));
    let refused = created((Action::Clone, &json!({})), &source, 0).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
}
