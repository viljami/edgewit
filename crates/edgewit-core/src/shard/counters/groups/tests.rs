use rstest::rstest;

use super::{Group, Groups, MOST};

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[rstest]
#[case::nothing_asked("", &[])]
#[case::every("_all", &["_all", "shop", "site"])]
#[case::name("shop", &["shop"])]
#[case::list("site,shop,none", &["shop", "site"])]
#[case::pattern("s*", &["shop", "site"])]
#[case::a_group_of_that_name("none,_all", &["_all"])]
fn groups_are_asked_for_by_name(#[case] asked: &str, #[case] shown: &[&str]) {
    let groups = Groups::default();
    groups.count(&names(&["shop", "site", "_all"]), 1);
    assert_eq!(groups.named(asked).into_keys().collect::<Vec<_>>(), shown);
}

#[test]
fn each_mention_counts() {
    let groups = Groups::default();
    groups.count(&names(&["shop", "shop"]), 3);
    groups.count(&names(&["shop"]), 4);
    groups.count(&[], 5);
    let shop = Group {
        query_total: 3,
        query_time_ms: 10,
    };
    assert_eq!(groups.named("_all")["shop"], shop);
}

#[test]
fn a_shard_counts_so_many_groups() {
    let groups = Groups::default();
    for n in 0..=MOST {
        groups.count(&[format!("g{n}")], 1);
    }
    groups.count(&names(&["g0"]), 1);
    let found = groups.named("_all");
    assert_eq!(found.len(), MOST);
    assert_eq!(found["g0"].query_total, 2);
}
