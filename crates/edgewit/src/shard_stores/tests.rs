use rstest::rstest;

use super::*;
use edgewit_core::catalog::IndexMeta;

/// The copies of one shard: its primary and a replica, each on a node or on none.
fn copies(primary: bool, replica: bool, initializing: bool) -> Vec<Copy> {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.number_of_replicas = 1;
    let mut copies = copies::of(&meta, "n1", None);
    copies[0].node = primary.then(|| "n1".to_owned());
    copies[1].node = replica.then(|| "n2".to_owned());
    copies[1].initializing = initializing;
    copies
}

#[rstest]
#[case::both(copies(true, true, false), Health::Green)]
#[case::no_replica(copies(true, false, false), Health::Yellow)]
#[case::a_replica_on_its_way(copies(true, true, true), Health::Yellow)]
#[case::no_primary(copies(false, true, false), Health::Red)]
fn a_shard_is_as_healthy_as_its_copies(#[case] copies: Vec<Copy>, #[case] health: Health) {
    assert_eq!(Health::of(&copies), health);
}
