//! Oniguruma syntax rewritten for `fancy-regex`.

use rstest::rstest;

use super::translate;

#[rstest]
#[case("(?<a>x)(?<b:c>y)", "(?P<_g0>x)(?P<_g1>y)")]
#[case("(?<=a)(?<!b)", "(?<=a)(?<!b)")]
#[case(r"\h{2}[\h_]\H", "[0-9a-fA-F]{2}[0-9a-fA-F_][^0-9a-fA-F]")]
#[case(r"\d\D[\d.]", "[0-9][^0-9][0-9.]")]
#[case(r"\w\W[\w-.]", r"[0-9A-Za-z_][^0-9A-Za-z_][0-9A-Za-z_\-.]")]
#[case(r"\s\S", r"[\t\n\x0B\f\r ][^\t\n\x0B\f\r ]")]
#[case(r"a\Z", r"a(?=\n?\z)")]
#[case("(?m)a(?mi:b)", "(?s)a(?si:b)")]
#[case(r"[(?<x>)]\(?<y>", r"[(?<x>)]\(?<y>")]
#[case("[[:alpha:]]]", "[[:alpha:]]]")]
#[case("[]a](?<n>)", r"[\]a](?P<_g0>)")]
#[case(".?*x(?*)", ".*x(?*)")]
fn oniguruma_becomes_fancy_regex(#[case] regex: &str, #[case] expected: &str) {
    assert_eq!(translate(regex).regex, expected);
}

#[test]
fn renamed_groups_keep_their_names_in_order() {
    let names = translate("(?<NUMBER:n:int>1)(?<b>2)").names;
    assert_eq!(
        names,
        vec![
            ("_g0".to_owned(), "NUMBER:n:int".to_owned()),
            ("_g1".to_owned(), "b".to_owned())
        ]
    );
}
