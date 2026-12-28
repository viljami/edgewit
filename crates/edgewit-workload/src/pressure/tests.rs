use super::*;

#[test]
fn a_resource_is_short_after_as_many_looks_in_a_row_as_it_takes() {
    let mut streak = Streak::default();
    let seen = [true, true, false, true, true, true, true, false];
    let short = seen.map(|is_short| streak.note(is_short, 3));
    assert_eq!(
        short,
        [false, false, false, false, false, true, true, false]
    );
}
