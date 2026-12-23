//! Which indices a disk budget lets go.

use std::{path::Path, sync::Arc};

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    alias::Alias,
    catalog::Catalog,
    ism::{Policy, managed::Managed},
};

/// Indices `a` (the oldest) to `d` of policy `p`, 10 bytes each on every node, and `x` of another policy. `d` stays.
fn usage(disks: &[Option<(u64, u64)>]) -> Usage {
    let member = |uuid: &str, policy: &str, stays: bool| Member {
        uuid: uuid.to_owned(),
        policy: policy.to_owned(),
        stays,
        goes_on: true,
    };
    let sizes = ["a", "b", "c", "d", "x"].map(|uuid| (uuid.to_owned(), 10));
    let storage = |disk: &Option<(u64, u64)>| Storage {
        disk: *disk,
        indices: BTreeMap::from(sizes.clone()),
    };
    Usage {
        nodes: disks.iter().map(storage).collect(),
        members: vec![
            member("a", "p", false),
            member("x", "other", true),
            member("b", "p", false),
            member("c", "p", false),
            member("d", "p", true),
        ],
    }
}

/// The indices of `p` that `condition` lets go.
fn gone(condition: impl Fn(&str) -> Found) -> String {
    let all = ["a", "b", "c", "d"];
    all.into_iter().filter(|uuid| condition(uuid).met).collect()
}

#[rstest]
#[case::room_for_all("40b", "")]
#[case::one_too_many("39b", "a")]
#[case::room_for_two("20b", "ab")]
#[case::room_for_one("10b", "abc")]
#[case::the_written_one_stays("1b", "abc")]
fn the_oldest_go_until_the_rest_fits(#[case] limit: &str, #[case] expected: &str) {
    let usage = usage(&[None]);
    assert_eq!(gone(|uuid| usage.over_total("p", uuid, limit)), expected);
    assert_eq!(usage.over_total("p", "a", limit).current, Some(40));
}

/// A replica takes space too.
#[test]
fn the_copies_on_every_node_count() {
    let usage = usage(&[None, None]);
    assert_eq!(gone(|uuid| usage.over_total("p", uuid, "40b")), "ab");
    assert_eq!(usage.over_total("p", "d", "40b").current, Some(80));
}

#[rstest]
#[case::enough("50b", "")]
#[case::one_byte_short("51b", "a")]
#[case::one_index_short("60b", "a")]
#[case::two_indices_short("61b", "ab")]
#[case::never_the_written_one("99b", "abc")]
#[case::percentage("5.10%", "")]
#[case::percentage_short("51%", "a")]
#[case::fraction_of_a_percentage("60.99%", "a")]
#[case::one_decimal("61.5%", "ab")]
#[case::as_much_as_the_disk("100b", "")]
#[case::more_than_the_disk("1gb", "")]
fn the_oldest_go_until_a_disk_has_space(#[case] least: &str, #[case] expected: &str) {
    let usage = usage(&[Some((100, 50))]);
    assert_eq!(gone(|uuid| usage.short_of_free("p", uuid, least)), expected);
    assert_eq!(usage.short_of_free("p", "a", least).current, Some(50));
}

#[test]
fn only_an_index_on_the_full_disk_frees_it() {
    let mut usage = usage(&[Some((100, 50)), Some((100, 5)), None]);
    usage.nodes[1].indices.remove("a");
    let found = |uuid: &str| usage.short_of_free("p", uuid, "15b");
    assert_eq!(gone(found), "b");
    assert_eq!(found("a").current, Some(5));
}

/// An index whose policy has ended or failed will not go, so its size frees nothing.
#[test]
fn the_next_index_goes_for_one_that_is_stuck() {
    let mut usage = usage(&[Some((100, 50))]);
    usage.members[0].goes_on = false;
    assert_eq!(gone(|uuid| usage.short_of_free("p", uuid, "60b")), "ab");
}

#[rstest]
#[case::size(json!("10gb"), true)]
#[case::percentage(json!("15%"), true)]
#[case::decimals(json!("7.25%"), true)]
#[case::whole_disk(json!("100%"), false)]
#[case::three_decimals(json!("7.255%"), false)]
#[case::no_digits(json!("%"), false)]
#[case::no_fraction(json!("7.%"), false)]
#[case::negative(json!("-1%"), false)]
#[case::no_unit(json!(10), false)]
fn free_space_is_a_size_or_a_percentage(#[case] value: Value, #[case] taken: bool) {
    match free("min_free_disk", &value) {
        Ok(text) => assert_eq!((json!(text), taken), (value, true)),
        Err(error) => {
            assert!(!taken, "{}", error.reason);
            assert!(error.reason.contains("[min_free_disk]"), "{}", error.reason);
        }
    }
}

struct NoDisks;

impl Disks for NoDisks {
    fn storage(&self) -> Result<Vec<Storage>, String> {
        Ok(Vec::new())
    }
}

/// An engine whose policies `p` and `q` manage an index each on the dates of `created`, with their names as uuids.
fn managed(dir: &Path, created: &[(&str, u64, &str)]) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    for id in ["p", "q"] {
        let policy = json!({"policy": {
            "description": "d", "default_state": "only", "states": [{"name": "only"}],
        }});
        let policy = Policy::parse(id, policy.to_string().as_bytes(), 0).unwrap();
        engine.ism().put(policy, None).unwrap();
    }
    for (name, date, policy) in created {
        let mut meta = IndexMeta::new(name).unwrap();
        (*name).clone_into(&mut meta.uuid);
        meta.creation_date = *date;
        if ["e", "f"].contains(name) {
            let written = Alias {
                is_write_index: (*name == "e").then_some(true),
                ..Alias::default()
            };
            meta.aliases.insert("write".to_owned(), written);
            meta.aliases.insert("read".to_owned(), Alias::default());
        }
        engine.catalog().create(meta.clone()).unwrap();
        engine.ism().add(&[meta], policy).unwrap();
    }
    engine
}

/// The members, oldest first, as `name policy`, with `stays` and `stuck` for those that do and are.
fn members(engine: &Engine) -> Vec<String> {
    let usage = Usage::of(engine, &NoDisks).unwrap();
    let shown = usage.members.iter().map(|member| {
        let mut shown = format!("{} {}", member.uuid, member.policy);
        shown.push_str(if member.stays { " stays" } else { "" });
        shown.push_str(if member.goes_on { "" } else { " stuck" });
        shown
    });
    shown.collect()
}

/// Indices of the same date go by name, and an alias without a write index keeps none.
#[test]
fn the_written_index_and_the_newest_of_each_policy_stay() {
    let dir = tempfile::tempdir().unwrap();
    let created = [
        ("f", 1, "p"),
        ("e", 2, "p"),
        ("d", 3, "q"),
        ("b", 4, "p"),
        ("a", 4, "p"),
    ];
    let engine = managed(dir.path(), &created);
    let expected = ["f p", "e p stays", "d q stays", "a p", "b p stays"];
    assert_eq!(members(&engine), expected);
}

/// Clients can write to an alias of one index without `is_write_index`.
#[rstest]
#[case::one_index(None, &["a p stays", "b p", "c p stays"])]
#[case::no_writes(Some(false), &["a p", "b p", "c p stays"])]
fn the_only_index_of_an_alias_stays(#[case] is_write: Option<bool>, #[case] expected: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let engine = managed(dir.path(), &[("a", 1, "p"), ("b", 2, "p"), ("c", 3, "p")]);
    let alias = Alias {
        is_write_index: is_write,
        ..Alias::default()
    };
    let changed = engine.catalog().update(&["a".to_owned()], |meta| {
        meta.aliases.insert("logs".to_owned(), alias.clone());
        Ok(())
    });
    changed.unwrap();
    assert_eq!(members(&engine), expected);
}

#[rstest]
#[case::failed(|entry: &mut Managed| entry.failed = true)]
#[case::ended(|entry: &mut Managed| entry.policy_completed = true)]
fn an_index_whose_policy_does_not_go_on_is_stuck(#[case] change: fn(&mut Managed)) {
    let dir = tempfile::tempdir().unwrap();
    let engine = managed(dir.path(), &[("a", 1, "p"), ("b", 2, "p")]);
    let mut entry = engine.ism().all_managed().unwrap().remove("a").unwrap();
    change(&mut entry);
    engine.ism().record("a", "a", Some(entry)).unwrap();
    assert_eq!(members(&engine), ["a p stuck", "b p stays"]);
}

/// The policy managed the index that had the name before.
#[test]
fn an_index_created_again_is_not_a_member() {
    let dir = tempfile::tempdir().unwrap();
    let engine = managed(dir.path(), &[("a", 1, "p"), ("b", 2, "p")]);
    let entry = engine.ism().all_managed().unwrap().remove("a").unwrap();
    let old = Managed {
        uuid: "old".to_owned(),
        ..entry
    };
    engine.ism().record("a", "a", Some(old)).unwrap();
    assert_eq!(members(&engine), ["b p stays"]);
}
