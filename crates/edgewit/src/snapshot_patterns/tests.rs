use rstest::rstest;

use super::Patterns;

#[rstest]
#[case::names(&["a", "b*"], &["a", "b*"], &[])]
#[case::every(&["_all"], &["*"], &[])]
#[case::excluded(&["a*", "-ab"], &["a*"], &["ab"])]
#[case::excluded_first(&["-ab", "a*"], &["a*"], &["ab"])]
#[case::only_excluded(&["-ab", "-b*"], &["*"], &["ab", "b*"])]
#[case::added(&["+a", "-ab"], &["a"], &["ab"])]
#[case::nothing(&[], &[], &[])]
fn exclusions_stand_anywhere(
    #[case] list: &[&str],
    #[case] chosen: &[&str],
    #[case] excluded: &[&str],
) {
    let list: Vec<String> = list.iter().map(ToString::to_string).collect();

    let read = Patterns::of(&list);

    assert_eq!(read.chosen, chosen);
    assert_eq!(read.excluded, excluded);
}
