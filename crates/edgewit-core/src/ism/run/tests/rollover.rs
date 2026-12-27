//! The action `rollover`, one run of ISM after the other.

use serde_json::{Value, json};

use super::actions::{Case, case, writes};
use crate::{alias::Alias, catalog::IndexMeta, shard::Change};

#[test]
fn a_rollover_waits_for_its_condition_and_happens_once() {
    let waits = case(&json!([{"rollover": {"min_doc_count": 1}}]), writes);
    let pending = [
        "attempt_rollover",
        "condition_not_met",
        "Pending rollover of index",
    ];
    assert_eq!(waits.run(), pending);
    let conditions = &waits.managed().info["conditions"];
    let expected = json!({"min_doc_count": {"condition": 1, "current": 0}});
    assert_eq!(conditions, &expected);

    let rolls = case(
        &json!([{"rollover": {"min_index_age": "1s"}}, {"rollover": {}}]),
        writes,
    );
    let done = "Successfully rolled over index";
    assert_eq!(rolls.run(), ["attempt_rollover", "completed", done]);
    let managed = rolls.managed();
    assert_eq!(
        managed.rolled_over_index_name.as_deref(),
        Some("logs-000002")
    );
    assert_eq!(managed.rollover_time, Some(rolls.now.get()));
    let again = "This index has already been rolled over using this alias, treating as a success [index=logs-1, alias=write]";
    assert_eq!(rolls.run(), ["attempt_rollover", "completed", again]);
    assert_eq!(
        rolls.engine.catalog().write_index("write").unwrap(),
        "logs-000002"
    );
}

#[test]
fn a_rollover_needs_an_alias_that_writes_to_the_index() {
    let rollover = json!([{"rollover": {}}]);
    let bare = case(&rollover, |_| {});
    let reason = "Missing rollover_alias index setting";
    assert_eq!(bare.run(), ["attempt_rollover", "failed", reason]);
    assert_eq!(bare.managed().consumed_retries, 1);

    let old = case(&rollover, |index| {
        index.settings.rollover_alias = Some("write".to_owned());
    });
    let mut other = IndexMeta::new("logs-2").unwrap();
    writes(&mut other);
    old.engine.catalog().create(other).unwrap();
    let reason = "Missing alias or not the write index when rollover";
    assert_eq!(old.run(), ["attempt_rollover", "failed", reason]);
}

fn explained(case: &Case) -> Value {
    case.managed().explain("logs-1", false)
}

/// The index that `case` rolled over to.
fn next(case: &Case) -> IndexMeta {
    case.engine.catalog().get("logs-000002").unwrap()
}

#[test]
fn an_empty_index_is_not_rolled_over_when_the_action_says_so() {
    let rollover = json!([{"rollover": {"prevent_empty_rollover": true}}]);
    let empty = case(&rollover, writes);
    let why = "Rollover prevented: index is empty (0 documents)";
    assert_eq!(empty.run(), ["attempt_rollover", "condition_not_met", why]);
    assert_eq!(explained(&empty)["rolled_over"], false);
    let condition = json!({"condition": "index must have at least 1 document", "current": 0});
    let shown = &empty.managed().info["conditions"];
    assert_eq!(shown, &json!({"prevent_empty_rollover": condition}));

    let (_, shard) = empty.engine.index_for("logs-1", "1").unwrap();
    let written = shard.write("1", |_| Ok(Change::Index("{}".to_owned())));
    written.unwrap();
    shard.refresh().unwrap();
    let done = "Successfully rolled over index";
    assert_eq!(empty.run(), ["attempt_rollover", "completed", done]);
    assert_eq!(explained(&empty)["rolled_over"], true);
}

#[test]
fn a_rollover_copies_the_aliases_when_asked() {
    let alias = Alias {
        search_routing: Some("a".to_owned()),
        is_write_index: Some(true),
        ..Alias::default()
    };
    let copies = case(&json!([{"rollover": {"copy_alias": true}}]), |index| {
        writes(index);
        index.aliases.insert("all".to_owned(), alias.clone());
    });
    let done = "Successfully rolled over and copied alias from to [index=logs-000002]";
    assert_eq!(copies.run(), ["attempt_rollover", "completed", done]);
    let aliases = next(&copies).aliases;
    let expected = Alias {
        is_write_index: None,
        ..alias
    };
    assert_eq!(aliases["all"], expected);
    assert_eq!(aliases["write"].is_write_index, Some(true));
}

/// The old index leaves an alias that does not say which index it writes to.
#[test]
fn a_rollover_may_find_no_alias_to_copy() {
    let copies = case(&json!([{"rollover": {"copy_alias": true}}]), |index| {
        writes(index);
        index.aliases.insert("write".to_owned(), Alias::default());
    });
    let done =
        "Successfully rolled over index to [index=logs-000002], no additional aliases to copy";
    assert_eq!(copies.run(), ["attempt_rollover", "completed", done]);
    assert_eq!(next(&copies).aliases["write"], Alias::default());
}

/// A deleted index gets no alias, and the action says so.
#[test]
fn aliases_cannot_be_copied_to_an_index_that_is_gone() {
    let actions = json!([{"rollover": {}}, {"rollover": {"copy_alias": true}}]);
    let copies = case(&actions, writes);
    copies.run();
    copies
        .engine
        .catalog()
        .delete(&["logs-000002".to_owned()])
        .unwrap();
    let why = "Successfully rolled over but failed to copy alias from to [index=logs-000002]";
    assert_eq!(copies.run(), ["attempt_rollover", "failed", why]);
    let cause = &copies.managed().info["cause"];
    assert_eq!(cause, "no such index [logs-000002]");
}

#[test]
fn an_index_may_be_passed_over() {
    let skips = case(&json!([{"rollover": {}}]), |index| {
        index.settings.rollover_skip = Some(true);
    });
    let done = "Skipped rollover action for";
    assert_eq!(skips.run(), ["attempt_rollover", "completed", done]);
    assert!(skips.engine.catalog().get("logs-000002").is_none());
}

#[test]
fn a_rollover_tells_why_it_failed() {
    let actions = json!([{"rollover": {"min_index_age": "1s"}}]);
    let fails = case(&actions, writes);
    let taken = IndexMeta::new("logs-000002").unwrap();
    fails.engine.catalog().create(taken).unwrap();
    let why = "Failed to rollover index";
    assert_eq!(fails.run(), ["attempt_rollover", "failed", why]);
    let managed = fails.managed();
    let cause = managed.info["cause"].as_str().unwrap_or_default();
    assert!(cause.contains("already exists"), "{cause}");
    assert!(!managed.info.contains_key("conditions"));
    assert_eq!(managed.consumed_retries, 1);
}
