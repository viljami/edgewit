use rstest::rstest;

use super::*;

/// Node `b` holds a replica of a shard whose primary is on `a`, in its third term.
#[rstest]
#[case::the_primary("a", 3, "b", true)]
#[case::the_same_node_in_an_older_term("a", 1, "b", false)]
#[case::a_later_term_than_known("a", 4, "b", false)]
#[case::another_node("c", 3, "b", false)]
#[case::no_replica_here("a", 3, "c", false)]
fn a_replica_takes_writes_only_from_the_current_primary(
    #[case] primary: &str,
    #[case] term: u64,
    #[case] local: &str,
    #[case] taken: bool,
) {
    let copies = Copies {
        primary: Some("a".to_owned()),
        term: 3,
        replicas: vec!["b".to_owned()],
        ..Copies::default()
    };
    let message = Records {
        uuid: "uuid".to_owned(),
        shard: 0,
        term,
        primary: primary.to_owned(),
        state_version: 1,
        records: Vec::new(),
        next_seq_no: None,
        repair: None,
        waits: false,
        again: false,
    };

    assert_eq!(is_current(&copies, &message, local), taken);
}
