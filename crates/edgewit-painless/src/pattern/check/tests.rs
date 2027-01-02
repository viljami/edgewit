use rstest::rstest;

use super::*;

/// The places are those that OpenSearch 3.10.1 names for these patterns.
#[rstest]
#[case::open_group("ab(c", 4)]
#[case::open_look_ahead("(?=", 3)]
#[case::closed_without_an_open("a)b", 0)]
#[case::nothing_repeated("*a", 0)]
#[case::repeated_twice("a**", 2)]
#[case::repeated_after_a_choice("a|*b", 2)]
#[case::three_marks("a???", 3)]
#[case::open_count("a{2", 3)]
#[case::open_count_after_a_comma("a{1,", 4)]
#[case::most_below_least("a{2,1}", 5)]
#[case::no_count("a{x}", 2)]
#[case::no_least("a{,5}", 2)]
#[case::large_count("a{99999999999}", 11)]
#[case::open_class("a[bc", 3)]
#[case::empty_class("[]", 1)]
#[case::backward_range("[b-a]", 3)]
#[case::range_to_a_kind("[a-\\w]", 4)]
#[case::name_with_a_digit_first("(?<1a>b)", 3)]
#[case::name_with_a_sign("(?<a_b>a)", 4)]
#[case::open_name("(?<n", 4)]
#[case::no_name("(?<>a)", 3)]
#[case::name_given_twice("(?<n>a)(?<n>b)", 11)]
#[case::python_name("(?P<n>a)", 2)]
#[case::unknown_flag("(?z)a", 2)]
#[case::group_named_later("\\k<n>(?<n>a)", 4)]
#[case::name_without_an_angle("\\ka", 2)]
#[case::unknown_kind("\\p{Foo}", 6)]
#[case::no_kind("\\p", 2)]
#[case::unknown_escape("\\y", 1)]
#[case::edge_in_a_class("[\\b]", 2)]
#[case::group_in_a_class("[\\1]", 2)]
#[case::name_in_a_class("[\\N]", 3)]
#[case::octal_without_digits("\\08", 2)]
#[case::short_hex("\\x4", 3)]
#[case::short_unicode("\\u004", 5)]
#[case::no_control("\\c", 1)]
#[case::nothing_after_the_backslash("a\\", 2)]
fn a_refusal_names_its_place(#[case] pattern: &str, #[case] place: usize) {
    assert_eq!(check(pattern, false), Err(place));
}

#[rstest]
#[case::count_after_a_count("a{1,2}{3}", 0)]
#[case::count_of_nothing("{1}", 0)]
#[case::possessive("a++b*+c?+", 0)]
#[case::closed_without_an_open("}a]", 0)]
#[case::class_with_brackets("[]a][^]a][a[bc]]", 0)]
#[case::dashes("[a-][-a][\\w-\\d][a-z&&[^b]]", 0)]
#[case::groups("(a)(?:b)(?<c>d)(?=e)(?<!f)(?>g)(?i:h)(?i)j", 2)]
#[case::named_group("(?<n>a)\\k<n>", 1)]
#[case::groups_that_are_none("\\(a\\)[(]\\Q(\\E", 0)]
#[case::octal_and_control("\\0101\\cA\\x41\\x{41}\\u0041", 0)]
#[case::kinds("\\p{Lu}\\pL\\p{Alpha}\\P{IsLatin}", 0)]
fn what_java_reads_has_this_many_groups(#[case] pattern: &str, #[case] groups: usize) {
    assert_eq!(check(pattern, false), Ok(groups));
}

#[test]
fn spaces_and_comments_count_only_without_the_flag() {
    assert_eq!(check("a *", true), Ok(0));
    assert_eq!(check("a # (\n", true), Ok(0));
    assert_eq!(check("a # (\n", false), Err(6));
}
