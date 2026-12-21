use std::collections::BTreeMap;

use rstest::rstest;

use super::{Split, split};

/// Each remote alias with its indices, comma-separated.
fn remote(entries: &[(&str, &str)]) -> BTreeMap<String, Vec<String>> {
    entries
        .iter()
        .map(|(alias, indices)| {
            (
                (*alias).to_owned(),
                indices.split(',').map(str::to_owned).collect(),
            )
        })
        .collect()
}

#[rstest]
#[case::local_only("logs,metrics", &["logs", "metrics"], &[])]
#[case::one_remote("logs,edge-1:logs", &["logs"], &[("edge-1", "logs")])]
#[case::alias_pattern("edge-*:logs-*", &[], &[("edge-1", "logs-*"), ("edge-2", "logs-*")])]
#[case::unknown_alias_stays_local("other:logs", &["other:logs"], &[])]
#[case::several_parts("edge-1:a, edge-1:b", &[], &[("edge-1", "a,b")])]
fn split_groups_an_expression_by_cluster(
    #[case] expr: &str,
    #[case] local: &[&str],
    #[case] remotes: &[(&str, &str)],
) {
    assert_eq!(
        split(expr, &["edge-1", "edge-2"]),
        Split {
            local: local.iter().map(|part| (*part).to_owned()).collect(),
            remote: remote(remotes),
        }
    );
}
