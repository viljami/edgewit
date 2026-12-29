use rstest::rstest;

use super::{Allow, Balancing, First, ONE, millionths};
use crate::state::{ClusterState, Command, Copies, IndexShards, Member};

#[rstest]
#[case::whole("2", Some(2 * ONE))]
#[case::part("0.45", Some(450_000))]
#[case::more_digits("0.1234567", Some(123_457))]
#[case::nothing("0", Some(0))]
#[case::without_end("Infinity", Some(1_000_000_000 * ONE))]
#[case::very_many("1e30", Some(1_000_000_000 * ONE))]
#[case::negative("-1", None)]
#[case::no_number("NaN", None)]
#[case::word("x", None)]
fn a_number_is_read_in_millionths(#[case] text: &str, #[case] expected: Option<u64>) {
    assert_eq!(millionths(text), expected);
}

#[rstest]
#[case::unset(None, None, First::NoPreference)]
#[case::the_older_one(None, Some("true"), First::Primary)]
#[case::the_newer_one(Some("REPLICA_FIRST"), Some("true"), First::Replica)]
#[case::off(Some("no_preference"), Some("false"), First::NoPreference)]
fn the_older_setting_counts_without_a_preference(
    #[case] first: Option<&str>,
    #[case] older: Option<&str>,
    #[case] expected: First,
) {
    let read = Balancing::from_settings(|name| match name {
        super::FIRST => first.map(str::to_owned),
        super::PRIMARY_FIRST => older.map(str::to_owned),
        _ => None,
    });
    assert_eq!(read.first, expected);
}

#[test]
fn unset_settings_are_the_defaults() {
    assert!(Balancing::from_settings(|_| None).is_default());
    assert!(!Balancing::from_settings(|_| Some("3".to_owned())).is_default());
}

#[rstest]
#[case("no_preference", Some(First::NoPreference))]
#[case("PRIMARY_FIRST", Some(First::Primary))]
#[case("replica_first", Some(First::Replica))]
#[case("replica", None)]
fn what_moves_first_is_read_in_any_case(#[case] text: &str, #[case] expected: Option<First>) {
    assert_eq!(First::read(text), expected);
}

/// A shard that should have one replica, in a cluster of `a` and `b`.
#[rstest]
#[case::whole(&["b"], &["b"], true)]
#[case::still_copied(&["b"], &[], false)]
#[case::without_the_replica(&[], &[], false)]
#[case::on_a_node_that_left(&["c"], &["c"], false)]
fn a_shard_is_active_with_all_its_copies(
    #[case] replicas: &[&str],
    #[case] in_sync: &[&str],
    #[case] expected: bool,
) {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b"]) {
        let member = Member {
            id: id.to_owned(),
            ..Member::default()
        };
        state.apply(&Command::Join(member), version);
    }
    let index = IndexShards {
        replicas: 1,
        ..IndexShards::default()
    };
    state.metadata.indices.insert("one".to_owned(), index);
    let copies = Copies {
        primary: Some("a".to_owned()),
        replicas: replicas.iter().map(ToString::to_string).collect(),
        in_sync: in_sync.iter().map(ToString::to_string).collect(),
        ..Copies::default()
    };
    assert_eq!(state.is_active("one", &copies), expected);
}

#[rstest]
#[case("ALWAYS", Allow::Always)]
#[case("indicesPrimariesActive", Allow::IndicesPrimariesActive)]
#[case("indices_primaries_active", Allow::IndicesPrimariesActive)]
#[case("indicesAllActive", Allow::IndicesAllActive)]
fn a_value_is_read_in_any_spelling(#[case] text: &str, #[case] expected: Allow) {
    assert_eq!(Allow::read(text), Some(expected));
    assert_eq!(Allow::read(expected.name()), Some(expected));
}

#[rstest]
#[case::none(0, 0, false)]
#[case::one_of_two(2, 1, true)]
#[case::two_of_two(2, 2, false)]
#[case::no_limit(-1, 100, true)]
fn as_many_move_as_the_setting_says(#[case] most: i32, #[case] moving: usize, #[case] room: bool) {
    let balancing = Balancing {
        at_once: most,
        ..Balancing::default()
    };
    assert_eq!(balancing.has_room(moving), room);
}
