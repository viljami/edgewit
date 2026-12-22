use rstest::rstest;

use super::rewound;
use crate::forward::store::Progress;

/// Terms were 1 and 2 when the cursor was stored.
#[rstest]
#[case::same_primaries(&[1, 2], "5000,40~60")]
#[case::a_new_primary(&[2, 2], "4000~5000,40~60")]
#[case::near_the_start(&[1, 3], "5000,0~60")]
fn a_new_primarys_shard_is_read_again_from_a_little_earlier(
    #[case] terms: &[u64],
    #[case] cursor: &str,
) {
    let progress = Progress {
        cursor: Some("5000,40~60".to_owned()),
        terms: vec![1, 2],
        ..Progress::default()
    };
    assert_eq!(rewound(&progress, terms, 2), Ok(Some(cursor.to_owned())));
}

#[test]
fn a_new_index_is_read_from_the_start() {
    assert_eq!(rewound(&Progress::default(), &[1], 1), Ok(None));
}
