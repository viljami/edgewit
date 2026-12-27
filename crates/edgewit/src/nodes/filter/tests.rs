use rstest::rstest;

use super::*;

/// Whether `list` selects a node `n1` with these roles in the zone `a`, neither the manager nor the node asked.
fn selected(list: &str, roles: &[&str]) -> bool {
    let candidate = Candidate {
        id: "Id1",
        name: "n1",
        ip: "10.0.0.1",
        roles: &roles.iter().map(ToString::to_string).collect::<Vec<_>>(),
        attributes: &[("zone".to_owned(), "a".to_owned())].into(),
        is_manager: false,
        is_local: false,
    };
    candidate.is_in(list)
}

#[rstest]
#[case::all("_all", true)]
#[case::local("_local", false)]
#[case::manager("_cluster_manager,_master", false)]
#[case::id("x,Id1", true)]
#[case::name("n1", true)]
#[case::pattern("n*", true)]
#[case::address("10.0.*", true)]
#[case::other("n2", false)]
#[case::attribute("zone:a", true)]
#[case::attribute_pattern("z*:*", true)]
#[case::other_attribute("zone:b", false)]
#[case::role("data:true", true)]
#[case::role_without_a_value("data:", true)]
#[case::other_role("ingest:true", false)]
#[case::manager_role("cluster_manager:true", true)]
#[case::older_name("master:true", true)]
#[case::coordinating_only("coordinating_only:true", false)]
#[case::not_the_role("data:false", false)]
#[case::taken_away("_all,data:false", false)]
#[case::not_taken_away("_all,ingest:false", true)]
#[case::added_again("data:false,_all", true)]
#[case::no_flag("data:x", false)]
fn a_filter_selects_a_node(#[case] list: &str, #[case] expected: bool) {
    assert_eq!(selected(list, &["cluster_manager", "data"]), expected);
}

#[rstest]
#[case::none(&[], true)]
#[case::another(&["remote_cluster_client"], true)]
#[case::data(&["data"], false)]
#[case::ingest(&["ingest"], false)]
#[case::manager(&["master"], false)]
fn a_node_without_work_of_its_own_coordinates_only(#[case] roles: &[&str], #[case] expected: bool) {
    assert_eq!(selected("coordinating_only:true", roles), expected);
}
