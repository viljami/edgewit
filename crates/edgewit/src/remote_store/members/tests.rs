use rstest::rstest;

use super::*;

fn member(name: &str, repository: Option<&str>) -> Member {
    let mut attributes = BTreeMap::from([("zone".to_owned(), name.to_owned())]);
    if let Some(repository) = repository {
        let name = "remote_store.segment.repository".to_owned();
        attributes.insert(name, repository.to_owned());
    }
    Member {
        id: name.to_owned(),
        name: name.to_owned(),
        attributes,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        ..Member::default()
    }
}

#[rstest]
#[case::neither(None, None, "")]
#[case::the_same(Some("a"), Some("a"), "")]
#[case::only_the_new_one(
    Some("a"),
    None,
    "a remote store node [n2] is trying to join a non remote store cluster"
)]
#[case::only_the_cluster(
    None,
    Some("a"),
    "a non remote store node [n2] is trying to join a remote store cluster"
)]
#[case::another_repository(
    Some("b"),
    Some("a"),
    "a remote store node [n2] is trying to join a remote store cluster with incompatible node attributes in \
     comparison with existing node [n1]"
)]
fn a_node_keeps_its_indices_where_the_cluster_does(
    #[case] joining: Option<&str>,
    #[case] existing: Option<&str>,
    #[case] refused: &str,
) {
    let checked = check(&member("n2", joining), &member("n1", existing));
    assert_eq!(checked.err().unwrap_or_default(), refused);
}

#[test]
fn every_member_is_checked() {
    let local = member("n1", Some("a"));
    let mut state = ClusterState::default();
    let mut join = |member: Member| {
        state.members.insert(member.id.clone(), member);
        check_all(&state, &local)
    };
    assert_eq!(join(local.clone()), Ok(()));
    let old = Member {
        version: "7.8.0".to_owned(),
        ..member("n2", Some("a"))
    };
    let since = edgewit_cluster::state::restore::SINCE;
    let released =
        ClusterState::default().all_have(since) && !env!("CARGO_PKG_VERSION").starts_with("7.8.");
    assert_eq!(join(old).is_err(), released);
    assert_eq!(join(member("n2", Some("a"))), Ok(()));
    let refused = join(member("n3", None)).unwrap_err();
    assert!(refused.contains("[n3]"), "{refused}");
}
