//! What an index may have, and what it keeps of its placement settings, while the cluster still has nodes that do not
//! know them.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::Peers;
use crate::{
    alias::parse_actions,
    catalog::{Catalog, IndexMeta},
    data_stream::Backing,
    engine::{Engine, Held},
    error::IndexError,
    ism::Policy,
    progress::Progress,
    rollup::run::Document,
    routing::Placement,
    settings::HIDDEN,
};

/// A cluster whose oldest node runs this version; it is asked nothing else.
#[derive(Debug)]
struct Oldest(u64, u64);

impl Peers for Oldest {
    fn stats(&self, _: &IndexMeta) -> Result<Vec<Held>, IndexError> {
        unreachable!()
    }

    fn aggregate(&self, _: &str, _: &Value) -> Result<Map<String, Value>, String> {
        unreachable!()
    }

    fn index(&self, _: &str, _: Vec<Document>) -> Result<(), String> {
        unreachable!()
    }

    fn bulk(&self, _: String, _: bool, _: bool) -> Result<Value, String> {
        unreachable!()
    }

    fn create_index(&self, _: &str, _: Vec<u8>, _: bool) -> Result<(), String> {
        unreachable!()
    }

    fn copy(&self, _: &str, _: &str, _: &Progress) -> Result<(), IndexError> {
        unreachable!()
    }

    fn delete_index(&self, _: &str) -> Result<(), IndexError> {
        unreachable!()
    }

    fn adopt_stream(&self, _: &str, _: Vec<u8>) -> Result<(), String> {
        unreachable!()
    }

    fn put_mapping(&self, _: &str, _: Vec<u8>) -> Result<(), IndexError> {
        unreachable!()
    }

    fn put_settings(&self, _: &str, _: Vec<u8>) -> Result<(), IndexError> {
        unreachable!()
    }

    fn put_files(&self, _: &[(String, String)]) -> Result<(), String> {
        unreachable!()
    }

    fn all_have(&self, since: (u64, u64)) -> bool {
        (self.0, self.1) >= since
    }

    fn change(&self, _: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        unreachable!()
    }
}

/// The engine of a node in a cluster whose oldest node runs `version`.
fn engine(dir: &Path, version: (u64, u64)) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.set_peers(Arc::new(Oldest(version.0, version.1)));
    engine
}

/// How a cluster whose oldest node runs `version` places the documents of an index created with `body`.
fn created(version: (u64, u64), body: &str) -> Result<Placement, IndexError> {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    engine.create_index(&engine.new_index("logs", body.as_bytes())?)?;
    Ok(engine.catalog().get("logs").unwrap().settings.placement())
}

const ROUTING_SHARDS: &str = r#"{"settings":{"number_of_shards":2,"number_of_routing_shards":4}}"#;
const PARTITION: &str = r#"{"settings":{"number_of_shards":2,"routing_partition_size":2},
    "mappings":{"_routing":{"required":true}}}"#;

const ROUTED_ALIAS: &str = r#"{"aliases":{"tenant-7":{"routing":"7"}}}"#;

/// A new index with a routed alias, and such an alias of an index that exists.
#[rstest]
#[case::an_older_node((7, 4), Some("the routing of an alias needs every node of the cluster to run Edgewit"))]
#[case::new_nodes_only((u64::MAX, 0), None)]
fn alias_routing_needs_every_node(#[case] version: (u64, u64), #[case] refused: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let routed = engine.new_index("routed", ROUTED_ALIAS.as_bytes()).unwrap();
    let plain = engine.new_index("plain", b"{}").unwrap();
    engine.create_index(&plain).unwrap();
    let action = br#"{"actions":[{"add":{"index":"plain","alias":"a","search_routing":"1,2"}}]}"#;
    let results = [
        engine.create_index(&routed),
        engine.update_aliases(&parse_actions(action).unwrap()),
    ];
    for result in results {
        let reason = result.err().map(|error| error.reason);
        assert_eq!(reason.is_some(), refused.is_some(), "{reason:?}");
        assert!(
            reason
                .unwrap_or_default()
                .starts_with(refused.unwrap_or_default())
        );
    }
}

/// An older node would go on writing to an index with a block it does not know.
#[rstest]
#[case::an_older_node((7, 4), true)]
#[case::new_nodes_only((u64::MAX, 0), false)]
fn blocks_need_every_node(#[case] version: (u64, u64), #[case] refused: bool) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let reason = "[index.blocks.*] needs every node of the cluster to run Edgewit";
    let body = br#"{"settings":{"index.blocks.write":true}}"#;
    let created = engine.create_index(&engine.new_index("logs", body).unwrap());
    for result in [created, engine.check_blocking(true)] {
        let refusal = result.err().map(|error| error.reason);
        assert_eq!(
            refusal.is_some_and(|text| text.starts_with(reason)),
            refused
        );
    }
    assert_eq!(engine.check_blocking(false), Ok(()));
}

/// An older node could not read a policy with an action it does not know, and with it none of the others.
#[rstest]
#[case::a_new_action((7, 10), "close", Some("the ISM action [close] needs every node of the cluster to run Edgewit 7.11 or later"))]
#[case::an_old_action((7, 10), "delete", None)]
#[case::new_nodes_only((7, 11), "close", None)]
fn new_ism_actions_need_every_node(
    #[case] version: (u64, u64),
    #[case] action: &str,
    #[case] refused: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let body = format!(
        r#"{{"policy":{{"description":"d","default_state":"s","states":[{{"name":"s","actions":[{{"{action}":{{}}}}]}}]}}}}"#
    );
    let policy = Policy::parse("p", body.as_bytes(), 0).unwrap();

    let reason = engine.check_policy(&policy).err().map(|error| error.reason);

    assert_eq!(reason.as_deref(), refused);
}

#[rstest]
#[case::an_older_node((23, 3), Some("a thing needs every node of the cluster to run Edgewit 23.4 or later"))]
#[case::new_nodes_only((23, 4), None)]
fn a_thing_needs_every_node(#[case] version: (u64, u64), #[case] refused: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let checked = engine(dir.path(), version).check_since("a thing", (23, 4));
    let reason = checked.err().map(|error| error.reason);
    assert_eq!(reason.as_deref(), refused);
}

#[rstest]
#[case::budget((7, 13), json!({"max_total_size": "1gb"}), Some("the ISM condition [max_total_size] needs every node of the cluster to run Edgewit 7.14 or later"))]
#[case::free_space((7, 13), json!({"min_free_disk": "5%"}), Some("the ISM condition [min_free_disk] needs every node of the cluster to run Edgewit 7.14 or later"))]
#[case::an_old_condition((7, 13), json!({"min_size": "1gb"}), None)]
#[case::new_nodes_only((7, 14), json!({"max_total_size": "1gb"}), None)]
#[case::state_age((23, 3), json!({"min_state_age": "1d"}), Some("the ISM condition [min_state_age] needs every node of the cluster to run Edgewit 23.4 or later"))]
#[case::alias((23, 3), json!({"no_alias": true}), Some("the ISM condition [no_alias] needs every node of the cluster to run Edgewit 23.4 or later"))]
#[case::cron((23, 3), json!({"cron": {"cron": {"expression": "0 0 * * *", "timezone": "UTC"}}}), Some("the ISM condition [cron] needs every node of the cluster to run Edgewit 23.4 or later"))]
#[case::alias_and_new_nodes((23, 4), json!({"no_alias": true}), None)]
fn new_conditions_need_every_node(
    #[case] version: (u64, u64),
    #[case] conditions: Value,
    #[case] refused: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let transitions = json!([{"state_name": "s", "conditions": conditions}]);
    let states = json!([{"name": "s", "transitions": transitions}]);
    let body = json!({"policy": {"description": "d", "default_state": "s", "states": states}});
    let policy = Policy::parse("p", body.to_string().as_bytes(), 0).unwrap();
    let rendered = policy.render(0);
    assert_eq!(rendered["states"][0]["transitions"], transitions);

    let reason = engine.check_policy(&policy).err().map(|error| error.reason);

    assert_eq!(reason.as_deref(), refused);
}

#[test]
fn an_older_node_keeps_new_indices_on_the_default_placement() {
    assert_eq!(created((7, 4), ROUTING_SHARDS).unwrap(), Placement::new(2));
    let refused = created((7, 4), PARTITION).unwrap_err();
    assert!(
        refused
            .reason
            .starts_with("[index.routing_partition_size] needs every node of the cluster"),
        "{}",
        refused.reason
    );
}

#[test]
fn a_cluster_of_new_nodes_places_documents_as_asked() {
    let now = (u64::MAX, 0);
    assert_eq!(created(now, ROUTING_SHARDS).unwrap().routing_shards, 4);
    assert_eq!(created(now, PARTITION).unwrap().partition, 2);
}

/// An older node would forget the alias when it rolls the stream over.
#[rstest]
#[case::a_stream((8, 0), "s", Some("an alias of a data stream needs every node of the cluster to run Edgewit 8.1 or later"))]
#[case::a_wildcard((8, 0), "s*", Some("an alias of a data stream needs every node of the cluster to run Edgewit 8.1 or later"))]
#[case::an_index((8, 0), "i", None)]
#[case::a_wildcard_that_takes_the_index((8, 0), "*", None)]
#[case::new_nodes_only((8, 1), "s", None)]
fn aliases_of_streams_need_every_node(
    #[case] version: (u64, u64),
    #[case] target: &str,
    #[case] refused: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let mut backing = IndexMeta::new(".ds-s-000001").unwrap();
    let hidden = (HIDDEN.to_owned(), "true".to_owned());
    backing.settings.without_effect.extend([hidden]);
    backing.data_stream = Some(Backing {
        stream: "s".to_owned(),
        timestamp_field: "@timestamp".to_owned(),
        aliases: BTreeMap::new(),
    });
    for meta in [backing, IndexMeta::new("i").unwrap()] {
        engine.catalog().create(meta).unwrap();
    }
    let body = format!(r#"{{"actions":[{{"add":{{"index":"{target}","alias":"a"}}}}]}}"#);
    let actions = parse_actions(body.as_bytes()).unwrap();

    let reason = engine
        .update_aliases(&actions)
        .err()
        .map(|error| error.reason);

    assert_eq!(reason.as_deref(), refused);
}

#[rstest]
#[case::an_older_node((14, 5), true)]
#[case::new_nodes_only((14, 6), false)]
fn a_keyword_without_an_index_has_terms_while_an_older_node_looks_for_them(
    #[case] version: (u64, u64),
    #[case] has_terms: bool,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let body = br#"{"mappings":{"properties":{"k":{"type":"keyword","index":false}}}}"#;
    engine
        .create_index(&engine.new_index("logs", body).unwrap())
        .unwrap();
    let mappings = engine.catalog().get("logs").unwrap().mappings;
    assert_eq!(mappings.has_terms("k"), has_terms);
}

/// An older node would drop both from what it writes.
#[rstest]
#[case::an_older_node((23, 1), true)]
#[case::new_nodes_only((23, 4), false)]
fn error_notifications_and_changes_of_policy_need_every_node(
    #[case] version: (u64, u64),
    #[case] refused: bool,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), version);
    let body = json!({"policy": {
        "description": "d", "default_state": "s", "states": [{"name": "s"}],
        "error_notification": {"channel": {"id": "c"}, "message_template": {"source": "x"}}
    }});
    let policy = Policy::parse("p", body.to_string().as_bytes(), 0).unwrap();
    let policy = engine.check_policy(&policy);
    let request = engine.check_ism("[a]");
    for (result, what) in [(policy, "[error_notification]"), (request, "[a]")] {
        let needs = "needs every node of the cluster to run Edgewit 23.4 or later";
        let expected = refused.then(|| format!("{what} {needs}"));
        assert_eq!(result.err().map(|error| error.reason), expected);
    }
}
