use rstest::rstest;

use super::parts;

#[rstest]
#[case::names("a,b", "+a +b")]
#[case::after_a_wildcard("a*,-ab", "+a* -ab")]
#[case::before_a_wildcard("-ab,a*", "+-ab +a*")]
#[case::without_a_wildcard("a,-b", "+a +-b")]
#[case::a_wildcard_that_is_a_name("-a*,-b", "+-a* -b")]
#[case::several("a*,-b*,c,-d", "+a* -b* +c -d")]
#[case::one_sign_only("a*,--b", "+a* --b")]
#[case::nothing("a*,-", "+a* -")]
fn a_sign_excludes_only_after_a_wildcard(#[case] expr: &str, #[case] expected: &str) {
    let read: Vec<String> = parts(expr)
        .map(|part| format!("{}{}", if part.excluded { '-' } else { '+' }, part.text))
        .collect();

    assert_eq!(read.join(" "), expected);
    let again: Vec<String> = parts(expr).map(|part| part.to_string()).collect();
    assert_eq!(again.join(","), expr);
}
