use rstest::rstest;

use super::Grouped;

const PAIRS: [(u32, u32); 7] = [(2, 9), (0, 4), (2, 3), (2, 9), (0, 5), (4, 1), (0, 4)];

fn groups(grouped: &Grouped) -> Vec<&[u32]> {
    (0..6).map(|group| grouped.of(group)).collect()
}

#[rstest]
#[case::as_they_come(false, [&[4, 5, 4][..], &[], &[9, 3, 9], &[], &[1], &[]])]
#[case::each_once(true, [&[4, 5][..], &[], &[3, 9], &[], &[1], &[]])]
fn numbers_are_with_their_group(#[case] once: bool, #[case] expected: [&[u32]; 6]) {
    let mut grouped = Grouped::new(5, || PAIRS.into_iter());
    if once {
        grouped.once();
    }

    assert_eq!(groups(&grouped), expected);
}

#[test]
fn one_group_has_all() {
    let grouped = Grouped::one([3, 1, 2].into_iter());

    assert_eq!(groups(&grouped)[..2], [&[3, 1, 2][..], &[]]);
}
